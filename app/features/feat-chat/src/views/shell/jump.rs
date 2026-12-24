//! Going to one message, wherever it is.

use gpui::Context;
use owncord_client::types::{ChannelId, MessageId, WindowKey};
use owncord_ui::{Key, Text, Toast, ToastKind};

use super::ServerShell;
use crate::views::search_panel::ThreadHit;

impl ServerShell {
    /// Shows `message` (a reply's original, a pin, a message link). A
    /// conversation on screen scrolls where it is, a DM popup and a thread
    /// panel included; any other opens first, a thread beside its parent
    /// channel. A thread nobody told this client about is read first; for a
    /// place the viewer does not see there is only a notice.
    pub fn jump_to(&mut self, channel: ChannelId, message: MessageId, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let navigator = m.navigator.clone();
        let nav = navigator.read(cx);
        let Some(session) = nav.session() else {
            return;
        };
        let shown = [nav.main_channel_shown(), nav.open_dm(), nav.thread_panel()];
        if !shown.contains(&Some(channel)) {
            let parent = m.threads.read(cx).get(session, channel).map(|t| t.parent);
            let main = parent.unwrap_or(channel);
            let seen = m.shown_tree().read(cx).channel(main).is_some()
                || m.direct.read(cx).is_dm(session, main);
            if !seen && parent.is_some() {
                Toast::new(ToastKind::Info, Text::new(Key::JumpChannelGone)).show(cx);
                return;
            }
            if !seen {
                let hit = ThreadHit {
                    session,
                    from: nav.main_channel(),
                    thread: channel,
                    message,
                };
                self.open_thread_hit(hit, cx);
                return;
            }
            self.select_channel(main, cx);
            if parent.is_some() {
                navigator.update(cx, |n, cx| {
                    if n.open_thread(channel) {
                        cx.notify();
                    }
                });
            }
        }
        self.chat
            .jump_to_message(session, WindowKey(channel), message, cx);
    }
}
