//! The window that deletes a channel's newest messages. Ported from
//! J3vb/OwnCord `Client/src/features/channels/sidebar/purgePrompt.ts`
//! (AGPL-3.0), as a window instead of a field in the menu.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Subscription, WeakEntity, Window, div,
};
use owncord_client::member_actions::MAX_PURGE;
use owncord_client::moderation::ModerationError;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::dialog::{buttons_of, close_later, error_line, frame, help, present};
use owncord_ui::{
    ButtonKind, FieldEvent, Key, OverlayHost, Text, TextField, Theme, Toast, ToastKind,
};

use crate::MemberActions;
use crate::StandingActions;
use crate::actions::ask;
use crate::parts::field_label;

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
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    actions: Rc<dyn MemberActions>,
    of: Purged,
    count: TextField,
    busy: bool,
    error: Option<Text>,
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
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            // Enter does not send: this cannot be undone.
            let _field = count.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, FieldEvent::Changed) && this.error.take().is_some() {
                    cx.notify();
                }
            });
            Self {
                host: host.downgrade(),
                window: handle,
                actions,
                of,
                count,
                busy: false,
                error: None,
                _field,
            }
        });
        present(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.count.focus_all(window, cx));
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let count = self.count.value(cx).trim().parse::<u32>().ok();
        let Some(count) = count.filter(|n| (1..=MAX_PURGE).contains(n)) else {
            let max = MAX_PURGE.to_string();
            self.error = Some(Text::new(Key::ModPurgeInvalid).arg("max", max));
            return;
        };
        let Some(api) = self.actions.members(self.of.session, cx) else {
            self.error = Some(Text::new(Key::ModPurgeFailed));
            return;
        };
        self.busy = true;
        self.error = None;
        let channel = self.of.channel;
        let actions: &dyn StandingActions = &*self.actions;
        let answer = ask(actions, async move { api.purge(channel, count).await }, cx);
        let name = self.of.name.clone();
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let (kind, said) = match answer {
                Ok(gone) => {
                    let (kind, key) = match gone {
                        0 => (ToastKind::Info, Key::ModPurgedNone),
                        1 => (ToastKind::Success, Key::ModPurgedOne),
                        _ => (ToastKind::Success, Key::ModPurged),
                    };
                    let said = Text::new(key).arg("count", gone.to_string());
                    (kind, said.arg("channel", name))
                }
                Err(e) => (ToastKind::Error, Text::new(refused(e))),
            };
            let in_window = this.update(cx, |this, cx| {
                this.busy = false;
                cx.notify();
                if answer.is_ok() {
                    close_later(&this.host, cx.entity_id(), this.window, cx);
                    return false;
                }
                this.error = Some(said.clone());
                true
            });
            // The window may be closed already: how it ended is told anyway.
            if !in_window.unwrap_or(false) {
                cx.update(|cx| Toast::new(kind, said).show(cx));
            }
        })
        .detach();
    }
}

impl Render for PurgeDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        let title = Text::new(Key::ModPurgeTitle).arg("channel", self.of.name.clone());
        let error = self.error.clone();
        frame(&t, title)
            .debug_selector(|| "mod-purge".into())
            .child(help(&t, Text::new(Key::ModPurgeBody)))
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
                (ButtonKind::Danger, Text::new(Key::ModPurgeSend)),
                true,
                self.busy,
                move |_, cx| {
                    cancel
                        .update(cx, |d, cx| {
                            close_later(&d.host.clone(), cx.entity_id(), d.window, cx);
                        })
                        .ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.send(cx)).ok();
                },
            ))
    }
}
