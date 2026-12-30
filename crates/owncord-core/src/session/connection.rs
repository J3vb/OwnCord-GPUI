//! Connection building blocks of a session (section 4.5): timing, the
//! socket abstraction, sequence and `cseq` tracking, backoff, gap-resume
//! delays and wake detection. The session task in [`crate::session`] wires
//! them together.

use crate::api::BoxFuture;
use owncord_proto::MAX_SIGN_IN_BYTES;
use owncord_transport::{Transport, TransportError, WsEvent, WsReader, WsWriter};
use std::sync::Arc;
use std::time::Duration;

mod backoff;
mod seq;

pub use backoff::{Backoff, gap_delay, jitter};
pub use seq::{CseqTracker, SeqState, SeqVerdict};

mod attempt;
mod cert_wait;
mod clock_step;
mod dial;
mod ended;
mod heard;
mod socket;
mod teardown;
mod unread;
mod woke;

pub(super) use attempt::Phase;
pub(super) use dial::RestartPlan;
pub(super) use ended::AttemptEnd;
pub use ended::DropCause;
pub(super) use heard::{Heard, Probe};
pub(super) use socket::{Inbound, Outbound, decode, write};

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
