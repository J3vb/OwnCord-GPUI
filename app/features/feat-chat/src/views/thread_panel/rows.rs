//! When the panel's messages are measured again.

use gpui::{Context, Entity};
use owncord_ui::MessageList;

use super::ThreadPanel;

impl ThreadPanel {
    /// Measures the messages again when a name they may show changed.
    pub(super) fn names_moved(&mut self, cx: &mut Context<Self>) {
        self.places_moved(cx);
        cx.notify();
    }

    /// The same where nothing else of the panel can have changed.
    pub(super) fn places_moved(&mut self, cx: &mut Context<Self>) {
        if self.names_seen.moved(self.models.read(cx), cx) {
            self.remeasure(cx);
        }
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
