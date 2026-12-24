//! The next second of the time on a voice channel's row.

use std::time::Duration;

use gpui::{Context, Task, Window};

use super::RoomTimer;

/// Draws the timer again on the next full second after `now`. Asked at each
/// draw, so a row out of view wakes nobody. Nor does one in a window behind
/// others: that is drawn again when it comes back.
pub(super) fn next(now: i64, window: &Window, cx: &Context<RoomTimer>) -> Option<Task<()>> {
    let wait = Duration::from_millis(1000 - now.rem_euclid(1000).unsigned_abs());
    window.is_window_active().then(|| {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |_, cx| cx.notify()).ok();
        })
    })
}
