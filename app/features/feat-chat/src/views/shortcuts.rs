//! What the shell's shortcuts do: moving between channels and direct
//! messages, reading the whole server, the emoji picker and the file window
//! (D-491). After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/navigation/channelNavigation.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use gpui::{Context, Entity, InteractiveElement, Window};
use owncord_client::types::{ChannelId, SessionId};
use owncord_viewmodel::step_in;

use super::expressions::PickerTab;
use super::shell::ServerShell;
use super::upload_tray::UploadTray;
use crate::actions::{
    AttachFiles, FocusMessageSearch, FocusSearch, MarkServerRead, NextChannel, NextUnread,
    OpenEmoji, OpenGifs, PreviousChannel, PreviousUnread,
};

/// Puts the shell's shortcuts on its element.
pub(super) fn on_actions<E: InteractiveElement>(el: E, cx: &Context<ServerShell>) -> E {
    el.on_action(cx.listener(|this, _: &NextChannel, w, cx| this.step_key(1, false, w, cx)))
        .on_action(cx.listener(|this, _: &PreviousChannel, w, cx| {
            this.step_key(-1, false, w, cx);
        }))
        .on_action(cx.listener(|this, _: &NextUnread, w, cx| this.step_key(1, true, w, cx)))
        .on_action(cx.listener(|this, _: &PreviousUnread, w, cx| {
            this.step_key(-1, true, w, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
            this.leave_floating(window, cx);
            this.toggle_switcher(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FocusMessageSearch, window, cx| {
            this.leave_floating(window, cx);
            this.focus_message_search(window, cx);
        }))
        .on_action(cx.listener(|this, _: &MarkServerRead, window, cx| {
            this.mark_server_read_key(window, cx);
        }))
        .on_action(cx.listener(|this, _: &OpenEmoji, window, cx| {
            if this.in_another_field(window, cx) {
                cx.propagate();
            } else {
                this.toggle_emoji_key(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &OpenGifs, window, cx| {
            if this.in_another_field(window, cx) {
                cx.propagate();
            } else {
                this.toggle_gifs(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &AttachFiles, window, cx| {
            let tray = this.key_tray(window, cx);
            tray.update(cx, |t, cx| t.pick_with_key(cx));
        }))
}

impl ServerShell {
    /// Whether the keyboard is in a text field that is no message box and
    /// belongs to no open picker, such as a search. It keeps the keys that
    /// change the channel or act on a message box.
    fn in_another_field(&self, window: &Window, cx: &gpui::App) -> bool {
        self.reaction_picker.is_none()
            && window.context_stack().iter().any(|c| c.contains("Input"))
            && self.focused_tray(window, cx).is_none()
    }

    fn step_key(&mut self, step: isize, unread: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_another_field(window, cx) {
            cx.propagate();
        } else {
            self.leave_floating(window, cx);
            self.step(step, unread, cx);
        }
    }

    /// Opens the channel `step` places on; with `unread`, the next one that
    /// way with something to read. In a direct message it moves through the
    /// direct messages.
    fn step(&mut self, step: isize, unread: bool, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let navigator = m.navigator.clone();
        let Some(session) = navigator.read(cx).session() else {
            return;
        };
        let from = navigator.read(cx).main_channel();
        let wanted = |c: ChannelId| !unread || (Some(c) != from && self.has_news(session, c, cx));
        let direct = m.direct.read(cx);
        let next = if from.is_some_and(|c| direct.is_dm(session, c)) {
            let pins = m.sidebar_pins.read(cx);
            let (pinned, recent) = pins.split(session, direct.entries(session).iter(), |e| e.id());
            let list: Vec<ChannelId> = pinned.iter().chain(&recent).map(|e| e.id()).collect();
            step_in(&list, from, step, wanted)
        } else {
            let layout = m.layout.read(cx);
            // An unread channel counts in a folded category too.
            let folded = |key: &owncord_viewmodel::GroupKey| {
                !unread
                    && m.server_key(session, cx)
                        .is_some_and(|server| layout.folded(server, key))
            };
            let pins = m.sidebar_pins.read(cx);
            let tree = m.shown_tree().read(cx);
            // Nothing steps to a muted channel that is hidden.
            let wanted = |c| wanted(c) && !m.left_out(session, c, from == Some(c), cx);
            tree.step_text_channel(from, step, pins, folded, wanted)
        };
        if let Some(next) = next {
            navigator.update(cx, |n, cx| {
                if n.open_channel(session, next) {
                    cx.notify();
                }
            });
        }
    }

    /// Whether `channel` has something to read: a muted one only with a
    /// mention.
    fn has_news(&self, session: SessionId, channel: ChannelId, cx: &gpui::App) -> bool {
        let m = self.models.read(cx);
        let (unread, mentions) = m.activity.read(cx).unread(session, channel);
        mentions > 0 || (unread > 0 && m.muted(session, channel, cx).is_none())
    }

    /// Shift+Escape reads the whole server, from the chat or its message
    /// box: another field or panel may have its own use for the key.
    fn mark_server_read_key(&mut self, window: &Window, cx: &mut Context<Self>) {
        let here = self.has_keyboard(window, cx) || self.input.composer.is_focused(window, cx);
        let session = self.models.read(cx).navigator.read(cx).session();
        if let Some(session) = session.filter(|_| here && !self.composing(cx)) {
            self.chat.mark_server_read(session, cx);
        }
    }

    /// The message box the keyboard is in: the channel's, a thread's or the
    /// direct message popup's.
    fn focused_tray<'a>(
        &'a self,
        window: &Window,
        cx: &'a gpui::App,
    ) -> Option<&'a Entity<UploadTray>> {
        let thread = self.thread_panel.read(cx).tray();
        let dm = self.dock.read(cx).tray();
        [&self.input.tray, thread, dm]
            .into_iter()
            .find(|t| t.read(cx).has_focus(window, cx))
    }

    /// The message box the keyboard is in, else the main one.
    pub(super) fn key_tray(&self, window: &Window, cx: &gpui::App) -> Entity<UploadTray> {
        self.focused_tray(window, cx)
            .unwrap_or(&self.input.tray)
            .clone()
    }

    /// Opens the emoji picker for the message box the keyboard is in, or
    /// closes the one that is open.
    fn toggle_emoji_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_reaction_picker(window, cx) {
            return;
        }
        let tray = self.key_tray(window, cx);
        if let Some(field) = tray.read(cx).field() {
            // A press that closed the popup before has no say in this.
            self.picker_shut_at = None;
            self.open_expressions(field, PickerTab::Emoji, window, cx);
        }
    }
}
