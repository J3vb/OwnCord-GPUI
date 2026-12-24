//! The keyboard in the Moderation Center. Escape closes the open item and
//! puts the keyboard on its row, and closes the center from there, as
//! J3vb/OwnCord (AGPL-3.0) `Client/src/features/moderation/queueParts.ts`
//! does it. What was typed and not sent waits for its item.

use gpui::{Context, KeyDownEvent, Window};

use super::list::rows::key;
use super::{Closed, ModerationCenter, Tab};
use crate::center::queue::Queue;

type Cx<'a> = Context<'a, ModerationCenter>;

impl ModerationCenter {
    /// The keyboard starts in the center when it opens.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Cx) {
        window.focus(&self.focus, cx);
    }

    /// What had the keyboard in here is gone, such as the button of a step
    /// that is done: the center keeps the keyboard.
    pub(super) fn keep_keyboard(&mut self, window: &mut Window, cx: &mut Cx) {
        let around = window.focus_lost_restore_target(cx);
        if around.is_some_and(|around| self.focus.contains(&around, window)) {
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let key = &ev.keystroke;
        let composing = self.note.is_composing(cx) || self.decision_note.is_composing(cx);
        if key.key != "escape" || key.modifiers.modified() || composing {
            return;
        }
        cx.stop_propagation();
        let Some(open) = self.open_item(cx) else {
            cx.emit(Closed);
            return;
        };
        self.close_item(&open, window, cx);
    }

    fn open_item(&self, cx: &Cx) -> Option<String> {
        let open = match (self.tab, &self.appeals) {
            (Tab::Reports, _) => self.reports.read(cx).open_id(),
            (Tab::Appeals, appeals) => appeals.as_ref()?.read(cx).open_id(),
        };
        open.map(str::to_owned)
    }

    fn close_item(&mut self, open: &str, window: &mut Window, cx: &mut Cx) {
        match (self.tab, &self.appeals) {
            (Tab::Appeals, Some(appeals)) => appeals.update(cx, Queue::close),
            _ => self.reports.update(cx, Queue::close),
        }
        if !self.keys.focus(&key(open), window, cx) {
            window.focus(&self.focus, cx);
        }
    }
}
