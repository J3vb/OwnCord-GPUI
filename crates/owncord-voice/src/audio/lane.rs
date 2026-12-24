//! One direction of the device thread: its open stream, which device the
//! selection resolves to, and what is remembered of breaks and failures.

use std::sync::Arc;
use std::time::{Duration, Instant};

use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind};

use super::backend::{Direction, OpenStream, StreamHealth};
use super::capture::Sender;
use super::frames::CHECK_EVERY;

/// A stream that breaks this many times on one device within
/// [`BREAK_WINDOW`] is given up for the call: the thread falls back.
pub(crate) const MAX_BREAKS: usize = 5;

/// The window [`MAX_BREAKS`] counts in.
pub(crate) const BREAK_WINDOW: Duration = Duration::from_secs(60);

/// Reopening after the n-th break waits `CHECK_EVERY * 2^(n-1)`.
pub(super) fn break_delay(breaks: usize) -> Duration {
    let shift = u32::try_from(breaks.saturating_sub(1))
        .unwrap_or(u32::MAX)
        .min(4);
    CHECK_EVERY * (1 << shift)
}

/// How long devices that failed stay skipped while no stream plays for
/// their lane (short in tests, so they need not wait).
pub(crate) const REFUSE_EXPIRY: Duration = if cfg!(test) {
    Duration::from_secs(1)
} else {
    Duration::from_secs(15)
};

/// A stream that runs this long after its direction was reported failed is
/// reported working (short in tests).
pub(crate) const SETTLE: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    Duration::from_secs(3)
};

/// The most often one direction logs a warning (a device that will not
/// open, a stream that breaks, glitches).
const WARN_EVERY: Duration = Duration::from_secs(60);

/// An open stream and the device it is on.
pub(super) struct Open {
    pub(super) device: DeviceId,
    pub(super) health: Arc<StreamHealth>,
    pub(super) since: Instant,
    /// Glitches already logged.
    pub(super) glitches: u64,
    /// The capture's sender thread; dropped after the stream.
    pub(super) sender: Option<Sender>,
    pub(super) stream: Option<OpenStream>,
}

impl Drop for Open {
    fn drop(&mut self) {
        // The stream stops calling back before its sender thread ends.
        drop(self.stream.take());
        drop(self.sender.take());
    }
}

/// The device `selected` resolves to in `listed`: itself when listed, else
/// the default (the first listed when none is marked). The flag says
/// whether that was a fallback from a chosen device.
pub(crate) fn resolve(
    selected: Option<&DeviceId>,
    listed: &[DeviceInfo],
) -> Option<(DeviceId, bool)> {
    if let Some(id) = selected
        && listed.iter().any(|d| d.id == *id)
    {
        return Some((id.clone(), false));
    }
    listed
        .iter()
        .find(|d| d.is_default)
        .or_else(|| listed.first())
        .map(|d| (d.id.clone(), selected.is_some()))
}

/// At most one warning per [`WARN_EVERY`].
#[derive(Debug, Default)]
pub(super) struct Throttle(Option<Instant>);

impl Throttle {
    pub(super) fn ready(&mut self, now: Instant) -> bool {
        if self
            .0
            .is_some_and(|last| now.duration_since(last) < WARN_EVERY)
        {
            return false;
        }
        self.0 = Some(now);
        true
    }
}

/// One direction's stream and what the thread remembers about it.
#[derive(Default)]
pub(super) struct Lane {
    pub(super) open: Option<Open>,
    /// Devices that did not open, or whose stream kept breaking: skipped
    /// while another device plays for this lane, until they leave the list
    /// (and return), the selection changes or a new call starts. With no
    /// stream open they are tried again at `expire_at`.
    pub(super) refused: Vec<DeviceId>,
    /// When the refusals of a lane with no open stream lapse.
    pub(super) expire_at: Option<Instant>,
    /// The device the counted breaks were on, and when they happened.
    pub(super) broke_on: Option<DeviceId>,
    pub(super) breaks: Vec<Instant>,
    /// No reopen before this (after a break).
    pub(super) retry_at: Option<Instant>,
    /// A failure was reported to the engine and no stream has run for
    /// [`SETTLE`] since.
    pub(super) reported: bool,
    /// The device the stream before was on: opening another one because it
    /// is gone tells the engine that this lane switched.
    pub(super) left: Option<DeviceId>,
    /// The chosen device the engine was told another one plays for.
    pub(super) passed_over: Option<DeviceId>,
    pub(super) warn: Throttle,
    pub(super) glitch_note: Throttle,
}

impl Lane {
    /// Forgets every failure (a new call or a new choice).
    pub(super) fn forgive(&mut self) {
        self.retry();
        self.reported = false;
        self.left = None;
        self.passed_over = None;
    }

    /// Lets every device be tried again at once.
    pub(super) fn retry(&mut self) {
        self.refused.clear();
        self.expire_at = None;
        self.broke_on = None;
        self.breaks.clear();
        self.retry_at = None;
    }
}

pub(super) fn kind_of(direction: Direction) -> DeviceKind {
    match direction {
        Direction::Input => DeviceKind::AudioInput,
        Direction::Output => DeviceKind::AudioOutput,
    }
}
