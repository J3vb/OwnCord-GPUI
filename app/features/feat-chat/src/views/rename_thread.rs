//! The Rename thread dialog, opened from the thread panel's menu: one name
//! field, prefilled, as the Create Thread dialog's (UI-31).

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, Styled as _, Task, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use owncord_client::types::{
    ActionOutcome, ChannelId, MAX_THREAD_NAME_CHARS, SessionId, ThreadAction, ThreadRow,
    WsErrorCode, thread_name_is_valid,
};
use owncord_ui::errors::refusal;
use owncord_ui::{FieldEvent, Key, OverlayHost, Text, TextField, Theme, Toast, ToastKind};

use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, present};

/// Why a change to a thread did not go through; `None` when it did.
/// `not_taken` says what is wrong with a change the server does not take.
pub(crate) fn edit_error(outcome: Option<ActionOutcome>, not_taken: Key) -> Option<Key> {
    match outcome {
        Some(ActionOutcome::Done) => None,
        Some(ActionOutcome::Refused(code)) => Some(refusal(
            code,
            &[
                (WsErrorCode::Forbidden, Key::ThreadEditForbidden),
                (WsErrorCode::NotFound, Key::ThreadEditGone),
                (WsErrorCode::BadRequest, not_taken),
                (WsErrorCode::ThreadLocked, Key::ThreadEditLocked),
            ],
            Key::ThreadEditFailed,
        )),
        Some(ActionOutcome::Unconfirmed) => Some(Key::ThreadCreateUnconfirmed),
        Some(ActionOutcome::NotSent) => Some(Key::ThreadCreateOffline),
        None => Some(Key::ThreadEditFailed),
    }
}

/// Says with a notice why a change to a thread did not go through.
pub(super) fn report(answer: Task<Option<ActionOutcome>>, cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Some(key) = edit_error(answer.await, Key::ThreadEditFailed) {
            cx.update(|cx| Toast::new(ToastKind::Error, Text::new(key)).show(cx));
        }
    })
    .detach();
}

/// "Rename thread" over the shell: a refusal shows in place and keeps the
/// typed name.
pub(crate) struct RenameThreadDialog {
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    thread: ChannelId,
    field: TextField,
    error: Option<Text>,
    busy: bool,
    _field_events: gpui::Subscription,
}

impl RenameThreadDialog {
    /// Opens the dialog over `shell`'s overlay to rename `row`.
    pub(crate) fn open(
        shell: &ServerShell,
        session: SessionId,
        row: &ThreadRow,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let (chat, host) = (Rc::clone(&shell.chat), shell.overlay.clone());
        let field = TextField::new(Text::new(Key::ThreadNameLabel), false, window, cx);
        field.set_value(row.name.to_string(), window, cx);
        let handle = window.window_handle();
        let thread = row.id;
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
                chat,
                host: host.downgrade(),
                window: handle,
                session,
                thread,
                field,
                error: None,
                busy: false,
                _field_events: sub,
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| {
            d.field.focus(window, cx);
        });
        dialog
    }

    /// Enter or Rename thread: checks the name, then asks the client.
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
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = self.chat.thread_action(
            self.session,
            ThreadAction::Update {
                thread: self.thread,
                name: Some(name),
                archived: None,
                locked: None,
                auto_archive_minutes: None,
                tags: None,
            },
            cx,
        );
        cx.spawn(async move |me, cx| {
            let outcome = task.await;
            let told = me.update(cx, |d, cx| d.answered(outcome, cx));
            // The dialog was closed before the answer came.
            if told.is_err()
                && let Some(key) = edit_error(outcome, Key::ThreadCreateBadRequest)
            {
                cx.update(|cx| Toast::new(ToastKind::Error, Text::new(key)).show(cx));
            }
        })
        .detach();
    }

    /// The client's answer: close, or show the refusal in place.
    fn answered(&mut self, outcome: Option<ActionOutcome>, cx: &mut Context<Self>) {
        self.busy = false;
        match edit_error(outcome, Key::ThreadCreateBadRequest) {
            None => close_later(&self.host, cx.entity_id(), self.window, cx),
            Some(key) => {
                self.error = Some(Text::new(key));
                cx.notify();
            }
        }
    }
}

impl Render for RenameThreadDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, save) = (cx.entity().downgrade(), cx.entity().downgrade());
        let host = self.host.clone();
        let window = self.window;
        frame(&t, Text::new(Key::ThreadRename))
            .debug_selector(|| "rename-thread".into())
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
                    .debug_selector(|| "rename-thread-field".into())
                    .child(self.field.render("rename-thread-input".into())),
            )
            .when_some(self.error.clone(), |d, e| {
                d.child(error_line(&t, "rename-thread-error", e))
            })
            .child(buttons(
                &t,
                "rename-thread",
                Text::new(Key::ThreadRename),
                true,
                self.busy,
                move |_, cx| {
                    drop(cancel.update(cx, |_, cx| close_later(&host, cx.entity_id(), window, cx)));
                },
                move |window, cx| {
                    drop(save.update(cx, |d, cx| d.submit(window, cx)));
                },
            ))
    }
}
