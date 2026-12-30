//! The post while the window is in the tray: what was written waits with the
//! drafts, its files with the uploads and its requests with their answers. The
//! next New Post in the forum takes them back.

use std::future::poll_fn;

use gpui::{App, Context, Window};
use owncord_client::types::PostOutcome;
use owncord_ui::dialog::window_closed;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{PostAnswers, PostForm};

use super::NewPostDialog;

/// Says that the post went out without `count` of its files.
pub(super) fn tell_left_out(count: usize, cx: &mut App) {
    let text = match count {
        0 => return,
        1 => Text::new(Key::ForumPostSkippedOne),
        n => Text::new(Key::ForumPostSkipped).arg("count", n.to_string()),
    };
    Toast::new(ToastKind::Warning, text).show(cx);
}

/// The answers of `form` that came while no dialog was there.
fn missed(form: &PostForm) -> Vec<(u64, PostOutcome)> {
    let mut came = Vec::new();
    for (number, answers) in &form.answers {
        while let Ok(outcome) = answers.borrow_mut().try_recv() {
            came.push((*number, outcome));
        }
    }
    came
}

impl NewPostDialog {
    /// Keeps what was written when the window closed. `false` when there is
    /// nothing to keep, or nowhere to keep it.
    pub(super) fn keep(&mut self, cx: &mut App) -> bool {
        if !self.is_in_use(cx) || !window_closed(self.window, cx) {
            return false;
        }
        let form = PostForm {
            title: self.title.value(cx).to_string(),
            message: self.message.value(cx).to_string(),
            tags: std::mem::take(&mut self.tags),
            request: self.request,
            sending: self.sending,
            repeat: self.repeat,
            maybe_made: self.maybe_made,
            answers: std::mem::take(&mut self.answers),
        };
        let (at, drafts) = (self.at(), self.models.read(cx).drafts.clone());
        drafts.update(cx, |d, _| d.keep_post(at, form))
    }

    /// Fills in the post written before the window closed, unless the server
    /// said since that it has it.
    pub(super) fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (at, drafts) = (self.at(), self.models.read(cx).drafts.clone());
        let Some(form) = drafts.update(cx, |d, _| d.take_post(at)) else {
            return;
        };
        let missed = missed(&form);
        let made = missed.iter().find_map(|(_, outcome)| match outcome {
            PostOutcome::Created { skipped, .. } => Some(skipped),
            _ => None,
        });
        if let Some(skipped) = made {
            (self.actions).end_post(self.session, self.forum, true, skipped);
            tell_left_out(skipped.len(), cx);
            return;
        }
        self.title.set_value(form.title, window, cx);
        self.message.set_value(form.message, window, cx);
        self.tags = form.tags;
        self.request = form.request;
        self.sending = form.sending;
        self.repeat = form.repeat;
        self.maybe_made = form.maybe_made;
        for (number, outcome) in missed {
            self.answered(number, outcome, window, cx);
        }
        if self.sending {
            self.hold(true, cx);
            self.message.set_locked(true, window, cx);
        }
        for (number, answers) in form.answers {
            let answered = !self.sending || number != self.request;
            self.listen(number, answers, answered, window, cx);
        }
        cx.notify();
    }

    /// Takes in the answers to request `number`; `answered` when one came
    /// already.
    pub(super) fn listen(
        &mut self,
        number: u64,
        answers: PostAnswers,
        mut answered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.answers.push((number, answers.clone()));
        let listener = cx.spawn_in(window, async move |this, cx| {
            loop {
                let next = poll_fn(|cx| answers.borrow_mut().poll_recv(cx)).await;
                // The session may end without an answer.
                let outcome = match next {
                    Some(outcome) => outcome,
                    None if answered => return,
                    None => PostOutcome::Unconfirmed,
                };
                answered = true;
                let there = this.update_in(cx, |d, window, cx| {
                    d.answered(number, outcome, window, cx);
                });
                if there.is_err() {
                    return;
                }
            }
        });
        self.listeners.push(listener);
    }
}
