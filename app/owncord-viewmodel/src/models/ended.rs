//! The end of a watched screen: it is let go after a moment.

use std::time::Duration;

use gpui::{App, EventEmitter, WeakEntity};

use crate::call::grid::{CallGrid, StreamEnded};

/// How long a watched screen that ended says so before it goes: the current
/// client's `ENDED_COVER_MS`.
pub const ENDED_COVER: Duration = Duration::from_secs(3);

impl EventEmitter<StreamEnded> for CallGrid {}

/// Lets go of the screen of ending `number` when its time is over, and tells
/// so.
pub(super) fn let_go(grid: WeakEntity<CallGrid>, number: u64, cx: &App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(ENDED_COVER).await;
        grid.update(cx, |g, cx| {
            if let Some(over) = g.let_go(number) {
                cx.emit(over);
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}
