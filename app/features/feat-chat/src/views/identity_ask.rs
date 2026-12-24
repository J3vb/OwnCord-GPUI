//! "A key for your calls" (UI-185): asks where the key of the user's calls is
//! kept on a computer without a password store. The join that needed it goes
//! on after the answer.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, WeakEntity, Window, div, px,
};
use owncord_ui::dialog::{buttons, card, close_later, error_line, help, present, title};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, OverlayHost, Text, Theme};
use owncord_viewmodel::VoiceCall;

use super::shell::ServerShell;
use super::voice_password::VoicePasswordDialog;
use crate::ChatActions;

impl ServerShell {
    /// Opens what a refused join waits for: the channel's password, or a
    /// place for the user's key.
    pub(super) fn ask_for_join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let voice = self.models.read(cx).voice.read(cx);
        let (password, key) = (
            voice.password_ask().is_some(),
            voice.identity_ask().is_some(),
        );
        if password
            && self
                .voice_password
                .as_ref()
                .is_none_or(|d| d.upgrade().is_none())
        {
            let dialog = VoicePasswordDialog::open(self, window, cx);
            self.voice_password = Some(dialog.downgrade());
        }
        if key
            && self
                .identity_ask
                .as_ref()
                .is_none_or(|d| d.upgrade().is_none())
        {
            let dialog = IdentityAskDialog::open(self, window, cx);
            self.identity_ask = Some(dialog.downgrade());
        }
    }
}

/// The dialog. It shows `VoiceCall::identity_ask`, closes when that is gone,
/// and ends it when it closes itself.
pub(crate) struct IdentityAskDialog {
    voice: Entity<VoiceCall>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    _subscriptions: [gpui::Subscription; 2],
}

impl IdentityAskDialog {
    /// Opens the dialog over `shell`'s overlay.
    pub(crate) fn open(shell: &ServerShell, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let (chat, host) = (Rc::clone(&shell.chat), shell.overlay.clone());
        let voice = shell.models.read(cx).voice.clone();
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let asked = cx.observe(&voice, |this: &mut Self, voice, cx| {
                if voice.read(cx).identity_ask().is_none() {
                    close_later(&this.host, cx.entity_id(), this.window, cx);
                }
                cx.notify();
            });
            // Escape, Cancel or a click beside it.
            let gone = cx.on_release(|this, cx| {
                this.voice.update(cx, |v, _| v.identity_closed());
            });
            Self {
                voice,
                chat,
                host: host.downgrade(),
                window: handle,
                _subscriptions: [asked, gone],
            }
        });
        present(&host, &dialog, window, cx);
        dialog
    }
}

impl Render for IdentityAskDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let ask = self.voice.read(cx).identity_ask();
        let line = |key| {
            help(&t, Text::new(key))
                .mb(t.space.s3)
                .text_size(t.text.md)
                .text_color(t.colors.text_normal)
        };
        let failed = ask.is_some_and(|a| a.failed);
        let (me, host, window) = (cx.entity_id(), self.host.clone(), self.window);
        let chat = Rc::clone(&self.chat);
        card(&t)
            .debug_selector(|| "call-key".into())
            .child(
                div()
                    .mb(t.space.s3)
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        icon(IconName::KeyRound)
                            .size(px(20.))
                            .flex_none()
                            .text_color(t.colors.text_warning),
                    )
                    .child(title(&t, Text::new(Key::CallKeyTitle)).mb_0()),
            )
            .child(line(Key::CallKeyWhy))
            .child(line(Key::CallKeyFile))
            .children(
                failed.then(|| error_line(&t, "call-key-error", Text::new(Key::CallKeyFailed))),
            )
            .child(buttons(
                &t,
                "call-key",
                Text::new(Key::CallKeyKeep),
                true,
                ask.is_some_and(|a| a.busy),
                move |_, cx| close_later(&host, me, window, cx),
                move |_, cx| chat.keep_identity_key(cx),
            ))
    }
}
