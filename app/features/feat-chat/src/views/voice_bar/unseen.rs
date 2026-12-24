//! Whether the bar of a recording can be seen: the microphone does not stay
//! open without the bar that shows it.

use gpui::{Context, Window};

use super::VoiceBar;

/// As many frames without the bar mean that something took its place, such as
/// the page of a session that ended.
const GONE: u8 = 5;

impl VoiceBar {
    /// Asked at every tick. A window that draws no frames, because it is
    /// minimised, says nothing about its bar.
    pub(super) fn is_unseen(&self, window: &Window, cx: &Context<Self>) -> bool {
        let me = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = me.update(cx, |bar, _| bar.unseen = bar.unseen.saturating_add(1));
        });
        // The settings lie over the chat, which is still drawn.
        let covered = self.models.read(cx).navigator.read(cx).settings().is_some();
        covered || self.unseen >= GONE
    }
}
