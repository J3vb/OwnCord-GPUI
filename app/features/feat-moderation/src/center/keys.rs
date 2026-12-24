//! The keyboard in the Moderation Center. Escape closes the open item and
//! puts the keyboard on its row, and closes the center from there, as
//! J3vb/OwnCord (AGPL-3.0) `Client/src/features/moderation/queueParts.ts`
//! does it. What was typed and not sent is asked about first.

use gpui::{Context, ElementId, KeyDownEvent, SharedString, Window};
use owncord_ui::{ButtonKind, ConfirmDialog, Key, Text};

use super::list::row_name;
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
            self.close(window, cx);
            return;
        };
        let typed = self.typed(self.tab, cx);
        let leave = move |this: &mut Self, window: &mut Window, cx: &mut Cx| {
            this.close_item(&open, window, cx);
        };
        self.unless_typed(typed, leave, window, cx);
    }

    /// Closes the center.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Cx) {
        let typed = self.typed(Tab::Reports, cx) || self.typed(Tab::Appeals, cx);
        self.unless_typed(typed, |_, _, cx| cx.emit(Closed), window, cx);
    }

    fn open_item(&self, cx: &Cx) -> Option<String> {
        let open = match (self.tab, &self.appeals) {
            (Tab::Reports, _) => self.reports.read(cx).open_id(),
            (Tab::Appeals, appeals) => appeals.as_ref()?.read(cx).open_id(),
        };
        open.map(str::to_owned)
    }

    /// Whether text for the open item of `tab` is not sent yet.
    fn typed(&self, tab: Tab, cx: &Cx) -> bool {
        let field = match tab {
            Tab::Reports => &self.note,
            Tab::Appeals => &self.decision_note,
        };
        !field.value(cx).trim().is_empty()
    }

    fn close_item(&mut self, open: &str, window: &mut Window, cx: &mut Cx) {
        match (self.tab, &self.appeals) {
            (Tab::Appeals, Some(appeals)) => appeals.update(cx, Queue::close),
            _ => self.reports.update(cx, Queue::close),
        }
        let row = ElementId::from(SharedString::from(row_name(open)));
        if !self.rows.focus(&row, window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    /// Runs `leave`, which drops what was typed; asks first when that is
    /// something.
    fn unless_typed(
        &mut self,
        typed: bool,
        leave: impl Fn(&mut Self, &mut Window, &mut Cx) + 'static,
        window: &mut Window,
        cx: &mut Cx,
    ) {
        if !typed {
            leave(self, window, cx);
            return;
        }
        let me = cx.weak_entity();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "mod-unsent",
            Text::new(Key::ModUnsentTitle),
            vec![Text::new(Key::ModUnsentBody)],
            Text::new(Key::Discard),
            ButtonKind::Danger,
            move |window, cx| {
                me.update(cx, |this, cx| leave(this, window, cx)).ok();
            },
            window,
            cx,
        );
        dialog.update(cx, |d, cx| {
            d.set_cancel_label(Text::new(Key::KeepEditing), cx)
        });
    }
}
