//! The window that sends an appeal (UI-117). What was typed stays when the
//! server refuses it.

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    div,
};
use owncord_client::moderation::ModerationError;
use owncord_client::standing::appeal_fits;
use owncord_ui::dialog::{buttons, close_later, error_line, frame, help, present, tell_if_closed};
use owncord_ui::moderation_words::{appeal_refused, plain_line};
use owncord_ui::{ComposerEditor, ComposerEvent, Key, OverlayHost, Text, Theme};

/// Sends the appeal's text.
pub(crate) type Send = Box<dyn Fn(String, &mut App) -> Task<Result<(), ModerationError>>>;

pub(crate) struct AppealDialog {
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    action: i64,
    title: Text,
    reason: SharedString,
    send: Send,
    body: ComposerEditor,
    busy: bool,
    error: Option<Key>,
    _typing: Subscription,
}

impl AppealDialog {
    /// Opens the window on `host` for action `action`.
    pub(crate) fn open(
        host: &Entity<OverlayHost>,
        action: i64,
        title: Text,
        reason: SharedString,
        send: Send,
        window: &mut Window,
        cx: &mut App,
    ) {
        let body = ComposerEditor::area(Text::new(Key::StandAppealBody), 4, 10, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let _typing = body.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, ComposerEvent::Changed) && this.error.take().is_some() {
                    cx.notify();
                }
            });
            Self {
                host: host.downgrade(),
                window: handle,
                action,
                title,
                reason,
                send,
                body,
                busy: false,
                error: None,
                _typing,
            }
        });
        present(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.body.focus(window, cx));
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let text = plain_line(&self.body.value(cx));
        cx.notify();
        if !appeal_fits(self.action, &text) {
            self.error = Some(Key::StandAppealTooLong);
            return;
        }
        self.busy = true;
        self.error = None;
        let answer = (self.send)(text, cx);
        cx.spawn(async move |this, cx| {
            let why = answer.await.err().map(appeal_refused);
            let told = this.update(cx, |this, cx| {
                this.busy = false;
                this.error = why;
                if why.is_none() {
                    this.close(cx);
                }
                cx.notify();
            });
            cx.update(|cx| tell_if_closed(&told, why.map(Text::new), cx));
        })
        .detach();
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }
}

impl Render for AppealDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        frame(&t, self.title.clone())
            .debug_selector(|| "appeal".into())
            .child(
                div()
                    .mb(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_normal)
                    .child(self.reason.clone()),
            )
            .child(help(&t, Text::new(Key::StandAppealRules)))
            .child(
                div()
                    .debug_selector(|| "appeal-body".into())
                    .child(self.body.render_area("appeal-body-field".into())),
            )
            .children(
                self.error
                    .map(|key| error_line(&t, "appeal-error", Text::new(key))),
            )
            .child(buttons(
                &t,
                "appeal",
                Text::new(Key::StandAppealSend),
                true,
                self.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.submit(cx)).ok();
                },
            ))
    }
}
