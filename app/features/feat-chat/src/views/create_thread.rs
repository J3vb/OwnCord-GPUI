//! The Create Thread dialog (UI-31): a name, prefilled from the message's
//! first line, then the thread opens in the right panel. A refusal shows in
//! place and keeps the typed name; a thread someone else started on the
//! same message first opens instead. As the current client's
//! (J3vb/OwnCord `Client/src/features/threads/CreateThreadDialog.ts`),
//! without its idle-period choice: the server's default (a day) applies.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::types::{
    ActionOutcome, ChannelId, MAX_THREAD_NAME_CHARS, MessageId, MessageRow, SessionId,
    ThreadAction, WsErrorCode, thread_name_is_valid,
};
use owncord_ui::errors::refusal;
use owncord_ui::{
    FieldEvent, Key, OverlayHost, Text, TextField, Theme, Toast, ToastKind, streamer,
};
use owncord_viewmodel::search::breaks_line;
use owncord_viewmodel::{ComposerDrafts, DraftKey};

use super::messages::author_names;
use super::plain::{lines, named};
use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present, window_closed};

/// The default name for a thread started on `content`: the first line of its
/// text with words in it, cut to fit. A name is read by everyone, so it has
/// no markup and nothing of a spoiler; `named` puts names for mention tokens.
/// Made while `streaming`, it names no server that the message invites to.
pub(crate) fn suggest_name(
    content: &str,
    streaming: bool,
    named: impl Fn(&str) -> String,
) -> String {
    let shown = lines(content, streaming);
    let line = shown
        .split(breaks_line)
        .map(|l| named(&l.split_whitespace().collect::<Vec<_>>().join(" ")))
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    line.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_THREAD_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// The dialog's line for how a create ended; `None` when it ended with a
/// thread to open (made, or someone else's on the same message).
pub(crate) fn outcome_error(outcome: Option<ActionOutcome>) -> Option<Key> {
    match outcome {
        Some(ActionOutcome::Done | ActionOutcome::Refused(Some(WsErrorCode::ThreadExists))) => None,
        Some(ActionOutcome::Refused(code)) => Some(refusal(
            code,
            &[
                (WsErrorCode::Forbidden, Key::ThreadCreateForbidden),
                (WsErrorCode::NotFound, Key::ThreadCreateGone),
                (WsErrorCode::RateLimited, Key::ThreadCreateRateLimited),
                (WsErrorCode::SlowMode, Key::SendFailSlowMode),
                (WsErrorCode::BadRequest, Key::ThreadCreateBadRequest),
                (WsErrorCode::TimedOut, Key::ThreadCreateTimedOut),
            ],
            Key::ThreadCreateFailed,
        )),
        Some(ActionOutcome::Unconfirmed) => Some(Key::ThreadCreateUnconfirmed),
        Some(ActionOutcome::NotSent) => Some(Key::ErrorNotConnected),
        None => Some(Key::ThreadCreateFailed),
    }
}

/// The answer to a dialog that was closed before it came: a refusal is told,
/// and a name that waits for the next window is forgotten with its thread made.
fn unseen_answer(
    outcome: Option<ActionOutcome>,
    drafts: &Entity<ComposerDrafts>,
    at: DraftKey,
    message: MessageId,
    cx: &mut App,
) {
    if let Some(key) = outcome_error(outcome) {
        Toast::new(ToastKind::Error, Text::new(key)).show(cx);
    } else {
        drafts.update(cx, |d, _| d.take_thread_name(at, message));
    }
}

/// "Create Thread" over the shell.
pub(crate) struct CreateThreadDialog {
    shell: WeakEntity<ServerShell>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    channel: ChannelId,
    message: MessageId,
    author: SharedString,
    field: TextField,
    /// The name it came with.
    suggested: String,
    drafts: Entity<ComposerDrafts>,
    error: Option<Text>,
    busy: bool,
    _events: [gpui::Subscription; 2],
}

impl CreateThreadDialog {
    /// Opens the dialog over `shell`'s overlay for a thread on `row`.
    pub(crate) fn open(
        shell: &ServerShell,
        shell_weak: WeakEntity<ServerShell>,
        session: SessionId,
        row: &MessageRow,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        let message = row.server_id()?;
        let (chat, host) = (Rc::clone(&shell.chat), shell.overlay.clone());
        let field = TextField::new(Text::new(Key::ThreadNameLabel), false, window, cx);
        let names = Rc::clone(&shell.names);
        let name = suggest_name(&row.content, streamer::on(cx), |line| {
            named(line, &names.borrow())
        });
        let drafts = shell.models.read(cx).drafts.clone();
        let channel = row.channel;
        let kept = drafts.update(cx, |d, _| {
            d.take_thread_name(DraftKey { session, channel }, message)
        });
        field.set_value(kept.unwrap_or_else(|| name.clone()), window, cx);
        let handle = window.window_handle();
        let author = SharedString::from(author_names(row, &names.borrow()).0);
        let dialog = cx.new(|cx| {
            let sub = field.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Submit => this.submit(window, cx),
                FieldEvent::Changed => {
                    if this.error.take().is_some() {
                        cx.notify();
                    }
                }
            });
            Self {
                shell: shell_weak,
                chat,
                host: host.downgrade(),
                window: handle,
                session,
                channel,
                message,
                author,
                field,
                suggested: name,
                drafts,
                error: None,
                busy: false,
                _events: [sub, cx.on_release(Self::released)],
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.field.focus(window, cx);
        });
        Some(dialog)
    }

    fn at(&self) -> DraftKey {
        DraftKey {
            session: self.session,
            channel: self.channel,
        }
    }

    /// A name the user wrote waits while the window is in the tray.
    fn released(&mut self, cx: &mut App) {
        let name = self.field.value(cx).to_string();
        let written = !name.trim().is_empty() && name != self.suggested;
        if written && window_closed(self.window, cx) {
            let (at, message) = (self.at(), self.message);
            self.drafts
                .update(cx, |d, _| d.keep_thread_name(at, message, name));
        }
    }

    /// Enter or Create thread: checks the name, then asks the client.
    fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let name = self.field.value(cx).trim().to_owned();
        if !thread_name_is_valid(&name) {
            self.error = Some(
                Text::new(Key::ThreadNameRequired).arg("max", MAX_THREAD_NAME_CHARS.to_string()),
            );
            cx.notify();
            return;
        }
        // The channel may have been left under the dialog: send nothing.
        let (session, channel, message) = (self.session, self.channel, self.message);
        let there = self
            .shell
            .read_with(cx, |s, _| {
                s.open.as_ref().map(|o| (o.session, o.channel)) == Some((session, channel))
            })
            .unwrap_or(false);
        if !there {
            close_later(&self.host, cx.entity_id(), self.window, cx);
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = self.chat.thread_action(
            session,
            ThreadAction::Create {
                channel,
                message,
                name,
                auto_archive_minutes: None,
            },
            cx,
        );
        let (at, drafts) = (self.at(), self.drafts.clone());
        cx.spawn(async move |me, cx| {
            let outcome = task.await;
            let told = me.update(cx, |d, cx| d.answered(outcome, cx));
            if told.is_err() {
                cx.update(|cx| unseen_answer(outcome, &drafts, at, message, cx));
            }
        })
        .detach();
    }

    /// The client's answer: open the thread, or show the refusal in place
    /// and keep the typed name.
    fn answered(&mut self, outcome: Option<ActionOutcome>, cx: &mut Context<Self>) {
        self.busy = false;
        match outcome_error(outcome) {
            None => {
                let (session, channel, message) = (self.session, self.channel, self.message);
                drop(self.shell.update(cx, |s, cx| {
                    s.open_started_thread(session, channel, message, cx);
                }));
                close_later(&self.host, cx.entity_id(), self.window, cx);
            }
            Some(key) => {
                self.error = Some(Text::new(key));
                cx.notify();
            }
        }
    }
}

impl Render for CreateThreadDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, create) = (cx.entity().downgrade(), cx.entity().downgrade());
        let host = self.host.clone();
        let window = self.window;
        frame(&t, Text::new(Key::ThreadCreateTitle))
            .debug_selector(|| "create-thread".into())
            .child(
                div()
                    .mb(t.space.s2)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::ThreadNameLabel).resolve().to_uppercase()),
            )
            .child(
                div()
                    .debug_selector(|| "create-thread-field".into())
                    .child(self.field.render("create-thread-input".into())),
            )
            .child(
                div().mt(t.space.s2).child(help(
                    &t,
                    Text::new(Key::ThreadCreateHint)
                        .arg("name", self.author.clone())
                        .arg("max", MAX_THREAD_NAME_CHARS.to_string()),
                )),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "create-thread-error", e))
            })
            .child(buttons(
                &t,
                "create-thread",
                Text::new(Key::ThreadCreateSubmit),
                true,
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, cx.entity_id(), window, cx)));
                },
                move |window, cx| {
                    drop(create.update(cx, |d, cx| d.submit(window, cx)));
                },
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_suggested_name_is_the_first_line_cut_to_fit() {
        let name = |content| suggest_name(content, false, str::to_owned);
        assert_eq!(name("\n  map vote  \nmore"), "map vote");
        assert_eq!(name(""), "");
        let long = "x".repeat(150);
        assert_eq!(
            suggest_name(&long, false, str::to_owned).chars().count(),
            MAX_THREAD_NAME_CHARS
        );
    }

    #[test]
    fn the_suggested_name_has_no_markup_and_no_spoiler() {
        let name = |content| suggest_name(content, false, str::to_owned);
        assert_eq!(
            name("**bold** *it* ||secret|| [the site](https://e.example)"),
            "bold it the site"
        );
        // A spoiler over several lines, and a message that is one.
        assert_eq!(name("||one\ntwo|| after"), "after");
        assert_eq!(name("||all of it||"), "");
    }

    #[test]
    fn the_suggested_name_names_no_invited_server_while_streaming() {
        let text = "**at** owncord://invite/ab?host=chat.example\nnow";
        let name = |streaming| suggest_name(text, streaming, str::to_owned);
        assert_eq!(name(false), "at owncord://invite/ab?host=chat.example");
        assert_eq!(name(true), "at Join with an invite link");
    }

    #[test]
    fn a_thread_that_won_the_race_opens_and_refusals_say_why() {
        assert_eq!(outcome_error(Some(ActionOutcome::Done)), None);
        assert_eq!(
            outcome_error(Some(ActionOutcome::Refused(Some(
                WsErrorCode::ThreadExists
            )))),
            None
        );
        assert_eq!(
            outcome_error(Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden)))),
            Some(Key::ThreadCreateForbidden)
        );
        assert_eq!(
            outcome_error(Some(ActionOutcome::NotSent)),
            Some(Key::ErrorNotConnected)
        );
        assert_eq!(outcome_error(None), Some(Key::ThreadCreateFailed));
    }
}
