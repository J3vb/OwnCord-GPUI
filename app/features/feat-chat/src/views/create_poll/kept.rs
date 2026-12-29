//! The poll while the window is in the tray: what was written waits with the
//! drafts and is there again when the dialog opens.

use gpui::{App, Context, Window};
use owncord_ui::dialog::{close_later, window_closed};
use owncord_viewmodel::PollForm;

use super::CreatePollDialog;

impl CreatePollDialog {
    /// Fills in the poll written before the window closed.
    pub(super) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.at;
        let Some(form) = self.drafts.update(cx, |d, _| d.take_poll(at)) else {
            return;
        };
        self.question.set_value(form.draft.question, window, cx);
        while self.answers.len() < form.draft.answers.len() {
            self.add_answer(window, cx);
        }
        for (a, (text, emoji)) in self.answers.iter_mut().zip(form.draft.answers) {
            a.field.set_value(text, window, cx);
            a.emoji = emoji;
        }
        self.hours = form.draft.hours;
        self.multi = form.draft.multi;
        self.sent = form.sent;
        self.changed(cx);
    }

    /// The poll was on its way when the last window closed, and the server
    /// has it now: unless it was changed since, the dialog is done.
    pub(super) fn posted_before(&mut self, cx: &mut Context<Self>) {
        let same = (self.sent.as_ref()).filter(|(sent, _)| *sent == self.draft(cx));
        if same.is_some_and(|(_, id)| self.drafts.read(cx).was_posted(*id)) {
            self.posted = true;
            close_later(&self.host, cx.entity_id(), self.window, cx);
        }
    }

    pub(super) fn released(&mut self, cx: &mut App) {
        if !self.posted && self.is_written(cx) && window_closed(self.window, cx) {
            let form = PollForm {
                draft: self.draft(cx),
                sent: self.sent.take(),
            };
            let at = self.at;
            self.drafts.update(cx, |d, _| d.keep_poll(at, form));
        }
    }

    pub(super) fn is_written(&self, cx: &App) -> bool {
        let written = |s: &str| !s.trim().is_empty();
        let draft = self.draft(cx);
        written(&draft.question) || draft.answers.iter().any(|a| written(&a.0))
    }
}
