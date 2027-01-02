//! The identity check (UI-67): the shield next to everybody in the user's
//! call, and what a click on it opens: the keys trusted for a person, or
//! the question whether to trust a new key. Both name people by their
//! username, as anybody can pick any nickname.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/peerVerification.ts`,
//! `Client/src/features/voice/trustedKeysPanel.ts` and
//! `Client/src/features/voice/IdentityMismatchModal.ts`.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, FocusHandle, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{KeyChange, PeerSecurity, SessionId, UserId};
use owncord_ui::fonts::mono_font;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::person_name;
use owncord_ui::{
    Button, ButtonKind, Key, OverlayHost, Text, Theme, ThemeTokens, Toast, ToastKind,
};
use owncord_viewmodel::{KeyLine, Shield, ShieldKind, ShieldOpens, key_lines};

use super::shell::ServerShell;
use crate::ChatActions;
use owncord_ui::dialog::{buttons_from_cancel, close_later, error_line, frame, help, present};

fn look(kind: ShieldKind, t: &ThemeTokens) -> (IconName, Hsla, Key) {
    let c = t.colors;
    match kind {
        ShieldKind::Own => (IconName::Shield, c.text_muted, Key::ShieldOwn),
        ShieldKind::Verified => (IconName::ShieldCheck, c.text_positive, Key::ShieldVerified),
        ShieldKind::FirstSight => (
            IconName::ShieldCheck,
            c.text_positive,
            Key::ShieldFirstSight,
        ),
        ShieldKind::Changed => (IconName::ShieldAlert, c.text_warning, Key::ShieldChanged),
        ShieldKind::Blocked => (IconName::ShieldAlert, c.text_danger, Key::ShieldBlocked),
        ShieldKind::Unverified => (IconName::ShieldAlert, c.text_danger, Key::ShieldUnverified),
        ShieldKind::Unknown => (
            IconName::ShieldQuestionMark,
            c.text_warning,
            Key::ShieldUnknown,
        ),
    }
}

/// `user`'s shield, `size` large: says on hover what it stands for and opens
/// what can be done about it.
pub(super) fn shield_mark(
    shell: &WeakEntity<ServerShell>,
    session: SessionId,
    user: UserId,
    shield: &Shield,
    size: f32,
    cx: &App,
) -> AnyElement {
    let (glyph, color, says) = look(shield.kind, Theme::of(cx));
    let number = shield.safety_number.as_deref().unwrap_or_default();
    let text = Text::new(says).arg("number", number.to_owned()).resolve();
    let id = user.get();
    let shell = shell.clone();
    div()
        .id(("shield", id.unsigned_abs()))
        .debug_selector(move || format!("shield-{id}"))
        .flex_none()
        .text_color(color)
        .child(icon(glyph).size(px(size)))
        .tooltip(tooltip(text))
        .when(shield.kind.opens().is_some(), |d| {
            owncord_ui::pressable(d, cx)
                .cursor_pointer()
                // Not a click on, or a drag of, the row it is in.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    drop(shell.update(cx, |s, cx| s.open_identity(session, user, window, cx)));
                })
        })
        .into_any_element()
}

/// The amber key of `user`, whose sound does not decrypt (UI-193).
pub(super) fn not_decrypted_mark(user: UserId, size: f32, cx: &App) -> AnyElement {
    let id = user.get();
    div()
        .id(("not-decrypted", id.unsigned_abs()))
        .debug_selector(move || format!("not-decrypted-{id}"))
        .flex_none()
        .text_color(Theme::of(cx).colors.text_warning)
        .child(icon(IconName::KeyRound).size(px(size)))
        .tooltip(tooltip(Text::new(Key::PersonNotDecrypted).resolve()))
        .into_any_element()
}

impl ServerShell {
    /// Opens what `user`'s shield stands for now.
    pub(crate) fn open_identity(
        &mut self,
        session: SessionId,
        user: UserId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identity = self.models.read(cx).voice.read(cx).identity(session);
        let shield = identity.shield(user, None);
        let (Some(opens), Some(peer)) = (
            shield.and_then(|s| s.kind.opens()),
            identity.peer(user).cloned(),
        ) else {
            return;
        };
        self.present_identity(session, peer, opens, window, cx);
    }

    /// Opens the warning about the key a notice was about, when the user
    /// asked for it. The call may be over: the notice kept the key.
    pub(super) fn show_key_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let voice = self.models.read(cx).voice.clone();
        if !voice.read(cx).has_key_review() {
            return;
        }
        if let Some(review) = voice.update(cx, |v, _| v.take_key_review()) {
            let opens = ShieldOpens::Warning;
            self.present_identity(review.session, review.peer, opens, window, cx);
        }
    }

    fn present_identity(
        &mut self,
        session: SessionId,
        peer: PeerSecurity,
        opens: ShieldOpens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let user = peer.user;
        let m = self.models.read(cx);
        let voice = m.voice.clone();
        let name = person_name(session, user, m, cx);
        let chat = Rc::clone(&self.chat);
        let host = self.overlay.downgrade();
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let watch = cx.observe(&voice, |this: &mut IdentityDialog, voice, cx| {
                let identity = voice.read(cx).identity(this.session);
                let opens = identity.shield(this.user, None);
                let warns = opens.and_then(|s| s.kind.opens()) == Some(ShieldOpens::Warning);
                let peer = identity.peer(this.user).cloned();
                this.follow(&peer, warns, cx);
            });
            let mut dialog = IdentityDialog {
                chat,
                host,
                window: handle,
                session,
                user,
                name,
                opens,
                peer: Some(peer),
                keys: None,
                busy: None,
                error: None,
                first: cx.focus_handle(),
                _watch: watch,
            };
            dialog.load(cx);
            dialog
        });
        present(&self.overlay, &dialog, window, cx);
        let first = dialog.read(cx).first.clone();
        window.focus(&first, cx);
    }
}

/// The dialog of one person's identity.
pub(crate) struct IdentityDialog {
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    user: UserId,
    name: SharedString,
    opens: ShieldOpens,
    /// Their key in the call. The warning keeps the one it was opened for:
    /// what is trusted is exactly the key whose number was shown.
    peer: Option<PeerSecurity>,
    /// The keys trusted for them; `None` when they cannot be read.
    keys: Option<Vec<KeyLine>>,
    /// The key being confirmed or forgotten.
    busy: Option<Arc<str>>,
    error: Option<Key>,
    /// Done or Cancel, which has the keyboard at first.
    first: FocusHandle,
    _watch: Subscription,
}

impl IdentityDialog {
    /// Their key in the call may have changed. One that needs the warning
    /// closes the list: room made there must not let that key in unseen.
    fn follow(&mut self, now: &Option<PeerSecurity>, warns: bool, cx: &mut Context<Self>) {
        if self.opens != ShieldOpens::Keys {
            return;
        }
        if warns {
            self.close(cx);
        } else if self.peer != *now {
            self.peer.clone_from(now);
            self.load(cx);
            cx.notify();
        }
    }

    /// Reads the trusted keys again.
    fn load(&mut self, cx: &mut Context<Self>) {
        if self.opens == ShieldOpens::Keys {
            let in_call = self.peer.as_ref().and_then(|p| p.key.as_deref());
            self.keys = (self.chat.trusted_keys(self.session, self.user, cx))
                .map(|keys| key_lines(keys, in_call));
        }
    }

    fn change(&mut self, key: Arc<str>, forget: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let task = if forget {
            self.chat.forget_key(self.session, self.user, &key, cx)
        } else {
            self.chat.confirm_key(self.session, self.user, &key, cx)
        };
        self.error = None;
        // Not tied to the dialog: that the change was not saved is said also
        // when it was closed meanwhile.
        cx.spawn(async move |this, cx| {
            let done = task.await;
            this.update(cx, |d, cx| d.changed(done, forget, cx)).ok();
            if done == KeyChange::NotSaved {
                cx.update(|cx| {
                    Toast::new(ToastKind::Error, Text::new(Key::TrustedKeysNotSaved)).show(cx);
                });
            }
        })
        .detach();
        self.busy = Some(key);
        cx.notify();
    }

    fn changed(&mut self, done: KeyChange, forget: bool, cx: &mut Context<Self>) {
        self.busy = None;
        self.load(cx);
        let warning = self.opens == ShieldOpens::Warning;
        match done {
            KeyChange::Done | KeyChange::NotSaved if warning => self.close(cx),
            KeyChange::Done | KeyChange::NotSaved | KeyChange::Kept => {}
            _ => {
                self.error = Some(match (warning, forget) {
                    (true, _) => Key::IdentityTrustFailed,
                    (false, true) => Key::TrustedKeysForgetFailed,
                    (false, false) => Key::TrustedKeysConfirmFailed,
                });
            }
        }
        cx.notify();
    }

    fn close(&self, cx: &mut Context<Self>) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    fn busy_with(&self, key: &str) -> bool {
        self.busy.as_ref().is_some_and(|k| **k == *key)
    }

    /// One key: its number, what it is, and what can be done with it.
    fn key_row(
        &self,
        n: usize,
        line: &KeyLine,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (tag, color) = match (line.in_call, line.confirm) {
            (true, true) => (Key::TrustedKeysInCallChanged, c.text_warning),
            (true, false) => (Key::TrustedKeysInCall, c.text_muted),
            (false, _) => (Key::TrustedKeysOlder, c.text_muted),
        };
        let button = if line.confirm {
            Some((ButtonKind::Primary, Key::TrustedKeysConfirm, false))
        } else {
            (line.forget).then_some((ButtonKind::Secondary, Key::TrustedKeysForget, true))
        };
        let key = Arc::clone(&line.key.key);
        let me = cx.entity().downgrade();
        let (loading, free) = (self.busy_with(&key), self.busy.is_none());
        div()
            .debug_selector(move || format!("trusted-key-{n}"))
            .mt(t.space.s2)
            .p(px(12.))
            .flex()
            .items_center()
            .gap(t.space.s3)
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(number(&line.key.safety_number, &t))
                    .child(
                        div()
                            .debug_selector(move || format!("trusted-key-tag-{n}"))
                            .mt(px(4.))
                            .text_size(t.text.sm)
                            .text_color(color)
                            .child(Text::new(tag).resolve()),
                    ),
            )
            .children(button.map(|(kind, label, forget)| {
                div()
                    .debug_selector(move || format!("trusted-key-button-{n}"))
                    .flex_none()
                    .child(
                        Button::new(("trusted-key", n), kind, Text::new(label))
                            .disabled(!free)
                            .loading(loading)
                            .on_click(move |_, cx| {
                                let key = Arc::clone(&key);
                                drop(me.update(cx, |d, cx| d.change(key, forget, cx)));
                            }),
                    )
            }))
    }

    fn keys(&self, t: &ThemeTokens, cx: &mut Context<Self>) -> gpui::Div {
        let me = cx.entity().downgrade();
        let empty = match &self.keys {
            None => Some(Text::new(Key::TrustedKeysUnreadable)),
            Some(keys) if keys.is_empty() => {
                Some(Text::new(Key::TrustedKeysNone).arg("name", self.name.clone()))
            }
            Some(_) => None,
        };
        let rows: Vec<AnyElement> = (self.keys.iter().flatten().enumerate())
            .map(|(n, line)| self.key_row(n, line, cx).into_any_element())
            .collect();
        let title = Text::new(Key::TrustedKeysTitle).arg("name", self.name.clone());
        frame(t, title)
            .debug_selector(|| "trusted-keys".into())
            .child(help(
                t,
                Text::new(Key::TrustedKeysHelp).arg("name", self.name.clone()),
            ))
            .children(empty.map(|e| help(t, e)))
            .children(rows)
            .when_some(self.error, |d, e| {
                d.child(error_line(t, "trusted-keys-error", Text::new(e)))
            })
            .child(
                div()
                    .mt(t.space.s3)
                    .child(help(t, Text::new(Key::TrustedKeysFootnote))),
            )
            .child(
                div().mt(t.space.s5).flex().justify_end().child(
                    div().debug_selector(|| "trusted-keys-done".into()).child(
                        Button::new(
                            "trusted-keys-done",
                            ButtonKind::Primary,
                            Text::new(Key::TrustedKeysDone),
                        )
                        .track_focus(&self.first)
                        .on_click(move |_, cx| {
                            drop(me.update(cx, |d, cx| d.close(cx)));
                        }),
                    ),
                ),
            )
    }

    fn warning(&self, t: &ThemeTokens, cx: &mut Context<Self>) -> gpui::Div {
        let (cancel, trust) = (cx.entity().downgrade(), cx.entity().downgrade());
        let shown = self
            .peer
            .as_ref()
            .and_then(|p| Some((p.key.clone()?, p.safety_number.clone()?)));
        let key = shown.as_ref().map(|(key, _)| Arc::clone(key));
        let line = |label: Key, value: AnyElement| {
            div()
                .mt(t.space.s2)
                .flex()
                .gap(t.space.s3)
                .child(
                    div()
                        .w(px(90.))
                        .flex_none()
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(label).resolve()),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let name = div()
            .truncate()
            .text_size(t.text.sm)
            .text_color(t.colors.text_normal)
            .child(self.name.clone());
        frame(t, Text::new(Key::IdentityTitle))
            .debug_selector(|| "identity-warning".into())
            .child(help(t, Text::new(Key::IdentityHelp)))
            .child(help(t, Text::new(Key::IdentityNote)))
            .child(line(Key::IdentityPerson, name.into_any_element()))
            .children(shown.map(|(_, safety)| {
                line(Key::IdentityNewKey, number(&safety, t).into_any_element())
            }))
            .when_some(self.error, |d, e| {
                d.child(error_line(t, "identity-error", Text::new(e)))
            })
            .child(buttons_from_cancel(
                t,
                "identity",
                Text::new(Key::IdentityTrust),
                (key.is_some(), self.busy.is_some()),
                &self.first,
                move |_, cx| {
                    drop(cancel.update(cx, |d, cx| d.close(cx)));
                },
                move |_, cx| {
                    if let Some(key) = key.clone() {
                        drop(trust.update(cx, |d, cx| d.change(key, false, cx)));
                    }
                },
            ))
    }
}

/// A safety number, half of it per line: easy to read out.
fn number(safety: &str, t: &ThemeTokens) -> gpui::Div {
    let groups: Vec<&str> = safety.split(' ').collect();
    let half = groups.len().div_ceil(2).max(1);
    div()
        .font_family(mono_font())
        .text_size(t.text.sm)
        .text_color(t.colors.text_normal)
        .children(groups.chunks(half).map(|g| div().child(g.join(" "))))
}

impl Render for IdentityDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        match self.opens {
            ShieldOpens::Keys => self.keys(&t, cx),
            ShieldOpens::Warning => self.warning(&t, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shield is read like a word; a fill is too pale for that in the
    /// light theme.
    #[test]
    fn the_shields_have_the_colours_of_words() {
        let t = ThemeTokens::light();
        let c = t.colors;
        for (kind, color) in [
            (ShieldKind::Verified, c.text_positive),
            (ShieldKind::Changed, c.text_warning),
            (ShieldKind::Blocked, c.text_danger),
        ] {
            assert_eq!(look(kind, &t).1, color, "{kind:?}");
        }
    }
}
