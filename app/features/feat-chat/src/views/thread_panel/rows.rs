//! When the panel's messages are drawn and measured again.

use gpui::{Context, Entity, Subscription};
use owncord_ui::MessageList;

use super::super::cached;
use super::ThreadPanel;

impl ThreadPanel {
    /// Draws `list` again on what its messages show; nothing else in the
    /// window does (G-781).
    pub(super) fn follow_rows(
        &self,
        list: &Entity<MessageList>,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let list = list.entity_id();
        let mut subs = vec![cached::follow_reply(&self.message_box, list, cx)];
        if let Some(shell) = self.shell.upgrade() {
            subs.extend(cached::follow_messages(&self.models, &shell, list, cx));
        }
        subs
    }

    /// Measures the messages again when a name they may show changed.
    pub(super) fn names_moved(&mut self, cx: &mut Context<Self>) {
        if self.names_seen.moved(self.models.read(cx), cx) {
            self.remeasure(cx);
        }
        cx.notify();
    }

    /// Measures the messages again: a name or a time in them may be longer.
    pub(super) fn remeasure(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.list.update(cx, MessageList::remeasure_all);
        }
        cx.notify();
    }

    /// The list of messages (tests).
    pub fn list(&self) -> Option<&Entity<MessageList>> {
        self.open.as_ref().map(|o| &o.list)
    }
}
