//! Why a screen cannot be captured.

/// Why nothing (more) can be shared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenProblem {
    /// This system cannot capture its screen this way.
    #[error("the system cannot capture its screen")]
    Unsupported,
    /// On Linux: GStreamer has no part that reads PipeWire.
    #[error("the part of GStreamer that reads PipeWire is missing")]
    NoPipeWirePart,
    /// The window was closed or the screen unplugged.
    #[error("the screen or window is gone")]
    Gone,
    /// The user closed the desktop's dialog without a choice.
    #[error("the user picked nothing")]
    Declined,
    /// The graphics card has no encoder for this, or it stopped working.
    #[error("the graphics card gives no video")]
    NoEncoder,
    /// The capture itself does not work.
    #[error("the screen could not be captured")]
    Failed,
}
