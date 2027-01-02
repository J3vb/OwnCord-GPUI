//! The window that deletes a channel's newest messages. Ported from
//! J3vb/OwnCord `Client/src/features/channels/sidebar/purgePrompt.ts`
//! (AGPL-3.0), as a window instead of a field in the menu.

use std::rc::Rc;

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Subscription, Window, div,
};
use owncord_client::member_actions::MAX_PURGE;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::dialog::{buttons_of, error_line, frame, help, present_form};
use owncord_ui::{ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, ToastKind};

use crate::MemberActions;
use crate::member::call;
use crate::parts::field_label;
use crate::questions;
use crate::sending::{Sending, Sends, told};

/// What the field starts with.
const FIRST: &str = "50";

/// The channel it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct Purged {
    /// The server.
    pub session: SessionId,
    /// The channel.
    pub channel: ChannelId,
    /// Its name with the hash, as it stands in a sentence.
    pub name: SharedString,
}

/// The window.
pub struct PurgeDialog {
    actions: Rc<dyn MemberActions>,
    of: Purged,
    count: TextField,
    sending: Sending,
    _field: Subscription,
}

fn count_label() -> Text {
    Text::new(Key::ModPurgeCount).arg("max", MAX_PURGE.to_string())
}

fn refused(e: ModerationError) -> Key {
    match e {
        ModerationError::Forbidden => Key::ModPurgeRefused,
        ModerationError::Gone => Key::ModPurgeGone,
        ModerationError::RateLimited => Key::ModRefusedLimit,
        ModerationError::Unconfirmed => Key::ModPurgeUnconfirmed,
        _ => Key::ModPurgeFailed,
    }
}

impl Sends for PurgeDialog {
    fn sending(&mut self) -> &mut Sending {
        &mut self.sending
    }
}

impl PurgeDialog {
    /// Opens the window on `host`.
    pub fn open(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn MemberActions>,
        of: Purged,
        window: &mut Window,
        cx: &mut App,
    ) {
        let count = TextField::new(count_label(), false, window, cx);
        count.set_value(FIRST.to_owned(), window, cx);
        let sending = Sending::new(host, window);
        let dialog = cx.new(|cx| {
            // Enter does not send: this cannot be undone.
            let _field = count.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, FieldEvent::Changed) {
                    this.typed(cx);
                }
            });
            Self {
                actions,
                of,
                count,
                sending,
                _field,
            }
        });
        present_form(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.count.focus_all(window, cx));
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.sending.busy {
            return;
        }
        cx.notify();
        let count = self.count.value(cx).trim().parse::<u32>().ok();
        let Some(count) = count.filter(|n| (1..=MAX_PURGE).contains(n)) else {
            let max = MAX_PURGE.to_string();
            self.sending.error = Some(Text::new(Key::ModPurgeInvalid).arg("max", max));
            return;
        };
        self.sending.start();
        let channel = self.of.channel;
        let answer = call(
            &self.actions,
            self.of.session,
            move |api| api.purge(channel, count),
            cx,
        );
        let name = self.of.name.clone();
        cx.spawn(async move |this, cx| {
            let (kind, said) = match answer.await {
                Ok(gone) => {
                    let (kind, key) = match gone {
                        0 => (ToastKind::Info, Key::ModPurgedNone),
                        1 => (ToastKind::Success, Key::ModPurgedOne),
                        _ => (ToastKind::Success, Key::ModPurged),
                    };
                    let said = Text::new(key).arg("count", gone.to_string());
                    (
                        kind,
                        said.arg("channel", name.trim_start_matches('#').to_owned()),
                    )
                }
                Err(e) => (ToastKind::Error, Text::new(refused(e))),
            };
            told(&this, kind, said, cx);
        })
        .detach();
    }
}

impl Render for PurgeDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        let asked = questions::purge(self.of.name.clone());
        let error = self.sending.error.clone();
        frame(&t, asked.title)
            .debug_selector(|| "mod-purge".into())
            .children(asked.lines.into_iter().map(|line| help(&t, line)))
            .child(field_label(count_label(), cx))
            .child(
                div()
                    .debug_selector(|| "mod-purge-count".into())
                    .child(self.count.render("mod-purge-field".into())),
            )
            .children(error.map(|e| error_line(&t, "mod-purge-error", e)))
            .child(buttons_of(
                &t,
                "mod-purge",
                (ButtonKind::Danger, asked.confirm),
                true,
                self.sending.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.send(cx)).ok();
                },
            ))
    }
}
