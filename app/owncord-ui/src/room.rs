//! The part of a window that the app draws in.

use gpui::{Pixels, Size, Window, size};

/// The size of `window` without what a phone keeps along the edges for its
/// notch, its home bar and its keyboard. What holds its height to the window
/// takes this size, or its last rows lie under the keyboard. On a desktop it is
/// the whole window.
#[must_use]
pub fn room(window: &Window) -> Size<Pixels> {
    let (all, kept) = (window.viewport_size(), window.insets().effective());
    size(
        all.width - kept.left - kept.right,
        all.height - kept.top - kept.bottom,
    )
}
