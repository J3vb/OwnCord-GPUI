//! Connection building blocks of a session (section 4.5): timing, the
//! socket abstraction, sequence and `cseq` tracking, backoff, gap-resume
//! delays and wake detection. The session task in [`crate::session`] wires
//! them together.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::MAX_SIGN_IN_BYTES;
use owncord_transport::{Transport, TransportError, WsEvent, WsReader, WsWriter};

/// A boxed `Send` future.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Timings of one session. [`SessionConfig::default`] is the production
/// set from section 4.5; tests shorten them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionConfig {
    /// JSON `ping` interval (30 s).
    pub heartbeat: Duration,
    /// WebSocket protocol ping interval (25 s).
    pub ws_ping: Duration,
    /// Silence after which the socket is dropped (62.5 s).
    pub silence: Duration,
    /// Deadline after a suspected wake (15 s).
    pub wake_deadline: Duration,
    /// Gap between monotonic and wall clock, or a late heartbeat, that
    /// counts as a wake (90 s).
    pub wake_gap: Duration,
    /// Backoff floor (1 s).
    pub backoff_base: Duration,
    /// Backoff ceiling (30 s).
    pub backoff_cap: Duration,
    /// A connection healthy this long resets the failure count (60 s).
    pub healthy_reset: Duration,
    /// How long one attempt waits for `auth_ok` (15 s).
    pub auth_reply: Duration,
    /// First sign-in deadline, restarted by each `SERVER_BUSY` (20 s).
    pub first_auth: Duration,
    /// First sign-in hard limit since the first attempt (70 s).
    pub first_auth_total: Duration,
    /// Outbox and expiry check interval (1 s).
    pub outbox_tick: Duration,
    /// A quiet period that resets the `cseq` gap streak (60 s).
    pub gap_quiet: Duration,
    /// Scale for the gap-resume delay ranges (1.0 = 1-5 s, 5-15 s, 15-30 s).
    pub gap_delay_unit: Duration,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            heartbeat: Duration::from_secs(30),
            ws_ping: Duration::from_secs(25),
            silence: Duration::from_millis(62_500),
            wake_deadline: Duration::from_secs(15),
            wake_gap: Duration::from_secs(90),
            backoff_base: Duration::from_secs(1),
            backoff_cap: Duration::from_secs(30),
            healthy_reset: Duration::from_secs(60),
            auth_reply: Duration::from_secs(15),
            first_auth: Duration::from_secs(20),
            first_auth_total: Duration::from_secs(70),
            outbox_tick: Duration::from_secs(1),
            gap_quiet: Duration::from_secs(60),
            gap_delay_unit: Duration::from_secs(1),
        }
    }
}

/// Capacity of the reader -> reducer queue per attempt (section 3.3).
pub const READER_QUEUE: usize = 1024;
/// Bytes of frames that queue may hold: three of the largest the protocol
/// allows.
pub const READER_QUEUE_BYTES: usize = 3 * MAX_SIGN_IN_BYTES;
/// Capacity of the writer queue per attempt (section 3.3).
pub const WRITER_QUEUE: usize = 256;

/// The read half of a server socket. `next` must be cancel-safe: dropping
/// the future before it completes loses no frame.
pub trait FrameReader: Send + 'static {
    /// The next event.
    fn next(&mut self) -> BoxFuture<'_, Result<WsEvent, TransportError>>;
}

/// The write half. Each call completes or fails within the write deadline
/// (10 s); after a failure the writer is unusable.
pub trait FrameWriter: Send + 'static {
    /// Sends one text frame.
    fn send_text(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>>;
    /// Sends a WebSocket protocol ping.
    fn ping(&mut self) -> BoxFuture<'_, Result<(), TransportError>>;
    /// Graceful close within the close deadline.
    fn close(self: Box<Self>) -> BoxFuture<'static, Result<(), TransportError>>;
}

/// A connected socket's halves.
pub type Socket = (Box<dyn FrameReader>, Box<dyn FrameWriter>);

/// Dials a server socket. Production uses [`TransportConnector`]; tests use
/// an in-memory connector from `owncord-testserver`.
pub trait Connector: Send + Sync + 'static {
    /// Opens one connection (DNS, TCP, TLS through the pin store, upgrade).
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>>;
}

/// The production connector over [`Transport::connect_ws`].
#[derive(Debug, Clone)]
pub struct TransportConnector {
    transport: Arc<Transport>,
}

impl TransportConnector {
    /// A connector for `transport`'s server.
    pub fn new(transport: Arc<Transport>) -> Self {
        Self { transport }
    }
}

impl Connector for TransportConnector {
    fn connect(&self) -> BoxFuture<'static, Result<Socket, TransportError>> {
        let t = Arc::clone(&self.transport);
        Box::pin(async move {
            let (r, w) = t.connect_ws().await?;
            Ok((
                Box::new(r) as Box<dyn FrameReader>,
                Box::new(w) as Box<dyn FrameWriter>,
            ))
        })
    }
}

impl FrameReader for WsReader {
    fn next(&mut self) -> BoxFuture<'_, Result<WsEvent, TransportError>> {
        // SplitStream::next is cancel-safe, and WsReader updates its closed
        // flag only after an item was taken.
        Box::pin(WsReader::next(self))
    }
}

impl FrameWriter for WsWriter {
    fn send_text(&mut self, text: String) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(WsWriter::send_text(self, text))
    }
    fn ping(&mut self) -> BoxFuture<'_, Result<(), TransportError>> {
        Box::pin(WsWriter::ping(self))
    }
    fn close(self: Box<Self>) -> BoxFuture<'static, Result<(), TransportError>> {
        Box::pin(WsWriter::close(*self))
    }
}

/// Wall-clock time in Unix ms. Injected so tests can simulate a suspend,
/// during which Linux monotonic time stops (G-035).
pub trait WallClock: Send + Sync + 'static {
    /// Now, Unix ms.
    fn now_ms(&self) -> u64;
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl WallClock for SystemClock {
    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }
}

/// Sequence state of a session (section 4.3, D-30): the applied watermark
/// of the current seq epoch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SeqState {
    /// Seq epochs started (a full resync starts a new one).
    pub epoch: u64,
    /// The highest seq applied in this epoch.
    pub applied: u64,
    /// The last epoch's watermark, while the `ready` that replaces its
    /// state has not been read.
    unsettled: Option<u64>,
}

/// What to do with a sequenced frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeqVerdict {
    /// At or below the watermark: drop before decoding.
    Duplicate,
    /// New: apply, then call [`SeqState::applied`].
    Apply,
}

impl SeqState {
    /// `auth_ok` with `replay_source: "none"`: a new epoch, watermark 0.
    /// [`SeqState::last_seq`] keeps the old one until [`SeqState::settle`].
    pub fn new_epoch(&mut self) {
        self.unsettled.get_or_insert(self.applied);
        self.epoch = self.epoch.saturating_add(1);
        self.applied = 0;
    }

    /// The new epoch's `ready` was read.
    pub fn settle(&mut self) {
        self.unsettled = None;
    }

    /// The `auth.last_seq` of the next dial. Until a `ready` was read this
    /// is still the last epoch's: the server takes 0 for a client that
    /// starts afresh and ends the call its last connection held.
    pub fn last_seq(&self) -> u64 {
        self.unsettled.unwrap_or(self.applied)
    }

    /// Classifies `seq`.
    pub fn check(&self, seq: u64) -> SeqVerdict {
        if seq <= self.applied {
            SeqVerdict::Duplicate
        } else {
            SeqVerdict::Apply
        }
    }

    /// Records `seq` as applied (or consumed by a decode failure).
    pub fn applied(&mut self, seq: u64) {
        self.applied = self.applied.max(seq);
    }
}

/// Per-socket `cseq` check (section 4.5).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CseqTracker {
    last: Option<u64>,
}

impl CseqTracker {
    /// Checks the `cseq` of one sequenced frame; returns `true` for a gap
    /// (the first frame must be 1, each next last + 1). Frames without
    /// `cseq` are not checked.
    pub fn observe(&mut self, cseq: Option<u64>) -> bool {
        let Some(c) = cseq else {
            return false;
        };
        let expected = match self.last {
            None => Some(1),
            Some(l) => l.checked_add(1),
        };
        self.last = Some(c);
        expected != Some(c)
    }
}

/// Reconnect backoff: exponential with full jitter between the floor and
/// `min(cap, base * 2^failures)` (section 4.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    base: Duration,
    cap: Duration,
    failures: u32,
}

impl Backoff {
    /// A backoff with no failures.
    pub fn new(base: Duration, cap: Duration) -> Self {
        Self {
            base,
            cap,
            failures: 0,
        }
    }

    /// Failures counted.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// Counts a failure and returns the delay before the next dial.
    pub fn fail(&mut self, rng: &mut fastrand::Rng) -> Duration {
        let shift = self.failures.min(16);
        self.failures = self.failures.saturating_add(1);
        let ceiling = self
            .base
            .saturating_mul(1_u32 << shift)
            .min(self.cap)
            .max(self.base);
        jitter(rng, self.base, ceiling)
    }

    /// The connection stayed healthy long enough: start over.
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

/// A uniform duration in `[lo, hi]`.
pub fn jitter(rng: &mut fastrand::Rng, lo: Duration, hi: Duration) -> Duration {
    if hi <= lo {
        return lo;
    }
    let lo_ms = u64::try_from(lo.as_millis()).unwrap_or(u64::MAX);
    let hi_ms = u64::try_from(hi.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(rng.u64(lo_ms..=hi_ms))
}

/// The delay before a gap resume for the `streak`-th gap (1-based): 1-5 s,
/// then 5-15 s, then 15-30 s, in units of `unit` (section 4.5).
pub fn gap_delay(rng: &mut fastrand::Rng, streak: u32, unit: Duration) -> Duration {
    let (lo, hi) = match streak {
        0 | 1 => (1, 5),
        2 => (5, 15),
        _ => (15, 30),
    };
    jitter(rng, unit.saturating_mul(lo), unit.saturating_mul(hi))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn cseq_starts_at_one_and_counts_gaps() {
        let mut t = CseqTracker::default();
        assert!(!t.observe(None));
        assert!(!t.observe(Some(1)));
        assert!(!t.observe(Some(2)));
        assert!(t.observe(Some(4)));
        assert!(!t.observe(Some(5)), "the count continues after a gap");
        let mut first = CseqTracker::default();
        assert!(first.observe(Some(2)), "the first frame must be 1");
        let mut max = CseqTracker {
            last: Some(u64::MAX),
        };
        assert!(max.observe(Some(0)), "overflow is a gap, not a wrap");
    }

    #[test]
    fn seq_epochs_and_watermark() {
        let mut s = SeqState::default();
        assert_eq!(s.check(1), SeqVerdict::Apply);
        s.applied(5);
        assert_eq!(s.check(5), SeqVerdict::Duplicate);
        assert_eq!(s.check(3), SeqVerdict::Duplicate);
        s.applied(4);
        assert_eq!(s.applied, 5);
        s.new_epoch();
        assert_eq!(s.applied, 0);
        assert_eq!(
            s.check(2),
            SeqVerdict::Apply,
            "a lower server seq is new in a new epoch"
        );
        s.applied(2);
        assert_eq!(s.last_seq(), 5, "no `ready` was read yet");
        s.new_epoch();
        assert_eq!(s.last_seq(), 5);
        s.settle();
        assert_eq!(s.last_seq(), 0);
    }

    #[test]
    fn gap_delays_follow_the_streak() {
        let mut rng = fastrand::Rng::with_seed(1);
        let u = Duration::from_secs(1);
        for _ in 0..100 {
            let a = gap_delay(&mut rng, 1, u);
            assert!(a >= Duration::from_secs(1) && a <= Duration::from_secs(5));
            let b = gap_delay(&mut rng, 2, u);
            assert!(b >= Duration::from_secs(5) && b <= Duration::from_secs(15));
            let c = gap_delay(&mut rng, 7, u);
            assert!(c >= Duration::from_secs(15) && c <= Duration::from_secs(30));
        }
    }

    proptest! {
        #[test]
        fn backoff_stays_within_bounds(seed in any::<u64>(), n in 1_u32..64) {
            let mut rng = fastrand::Rng::with_seed(seed);
            let base = Duration::from_secs(1);
            let cap = Duration::from_secs(30);
            let mut b = Backoff::new(base, cap);
            for i in 0..n {
                let d = b.fail(&mut rng);
                prop_assert!(d >= base && d <= cap, "{d:?}");
                let ceiling = base.saturating_mul(1_u32 << i.min(16)).min(cap);
                prop_assert!(d <= ceiling.max(base));
            }
            b.reset();
            prop_assert_eq!(b.failures(), 0);
        }
    }
}
