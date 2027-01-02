//! The message box under a conversation: the main pane, the DM popup and the
//! thread panel each hold one [`PaneBox`] and call it at the same moments.
//! What a pane does besides stays with the pane.

use std::rc::Rc;

use gpui::{App, AppContext as _, Context, Entity, Pixels, WeakEntity, Window, px};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::{ComposerEditor, OverlayHost, Text};
use owncord_viewmodel::{DraftKey, ViewModels};

use super::conversation::Conversation;
use super::message_box::MessageBox;
use super::messages::Names;
use super::opened_focus::focus_opened;
use super::own_typing::OwnTyping;
use super::posting::PostingGate;
use super::shell::ServerShell;
use super::upload_tray::{Pane, UploadTray};
use crate::ChatActions;

/// What a [`PaneBox`] is made from.
pub(super) struct BoxParts {
    pub(super) models: Entity<ViewModels>,
    pub(super) chat: Rc<dyn ChatActions>,
    pub(super) names: Names,
    pub(super) overlay: Entity<OverlayHost>,
    pub(super) shell: WeakEntity<ServerShell>,
    pub(super) pane: Pane,
    /// The placeholder until a conversation is shown.
    pub(super) placeholder: Text,
}

/// The message box of one pane, with its files, its lock and the drafts and
/// typing that follow its text.
pub(crate) struct PaneBox {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    overlay: Entity<OverlayHost>,
    shell: WeakEntity<ServerShell>,
    pub(crate) composer: ComposerEditor,
    /// The autocomplete list, the reply and what is sent.
    pub(crate) message_box: Entity<MessageBox>,
    /// The box itself with its files (UI-23), its own view.
    pub(crate) tray: Entity<UploadTray>,
    pub(crate) posting: PostingGate,
    own_typing: OwnTyping,
}

/// How much height the autocomplete list takes at most. The popup is short:
/// a few rows, the rest by scrolling.
fn list_rows(pane: Pane) -> Pixels {
    match pane {
        Pane::Main | Pane::Thread => px(320.),
        Pane::Dm => px(180.),
    }
}

impl PaneBox {
    pub(super) fn new(parts: BoxParts, window: &mut Window, cx: &mut App) -> Self {
        let BoxParts {
            models,
            chat,
            names,
            overlay,
            shell,
            pane,
            placeholder,
        } = parts;
        let composer = ComposerEditor::new(placeholder, window, cx);
        let message_box = {
            let (models, chat, composer) = (models.clone(), Rc::clone(&chat), composer.clone());
            let rows = list_rows(pane);
            cx.new(|cx| MessageBox::new(models, chat, names, composer, rows, window, cx))
        };
        let tray = {
            let (models, shell) = (models.clone(), shell.clone());
            cx.new(|cx| UploadTray::new(models, &message_box, shell, pane, window, cx))
        };
        Self {
            models,
            chat,
            overlay,
            shell,
            composer,
            message_box,
            tray,
            posting: PostingGate::default(),
            own_typing: OwnTyping::default(),
        }
    }

    /// The composer's text changed. An edit by the viewer is kept as the
    /// draft and tells the others the viewer types.
    pub(super) fn changed(&mut self, cx: &mut App) {
        let text = self.composer.value(cx);
        if self.message_box.read(cx).restored(&text) {
            self.own_typing.put(&text);
        }
        if !self.own_typing.edited(&text) {
            return;
        }
        let Some((session, channel)) = self.message_box.read(cx).place() else {
            return;
        };
        if !text.is_empty() {
            self.chat.typing(session, channel, cx);
        }
        self.message_box.update(cx, |b, cx| b.keep_draft(cx));
    }

    /// Leaves the conversation `pane` shows: its text becomes its draft, and
    /// an edit in it is dropped.
    pub(super) fn leave(
        &mut self,
        pane: Option<&Entity<Conversation>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(pane) = pane {
            pane.update(cx, |c, cx| c.leave(cx));
        }
        let place = self.message_box.read(cx).place();
        self.message_box.update(cx, |b, cx| b.park(window, cx));
        self.own_typing.put("");
        if let Some((_, channel)) = place {
            // Later: the shell may be the one that leaves.
            let shell = self.shell.clone();
            cx.defer(move |cx| {
                drop(shell.update(cx, |s, cx| s.drop_edit_in(channel, cx)));
            });
        }
        self.tray.update(cx, |t, cx| t.show(None, window, cx));
    }

    /// Enters a conversation: its files and draft are back, and the box has
    /// the keyboard.
    pub(super) fn enter(
        &mut self,
        session: SessionId,
        channel: ChannelId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let key = DraftKey { session, channel };
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        let draft = (self.message_box).update(cx, |b, cx| b.enter(session, channel, window, cx));
        self.own_typing.put(&draft);
        focus_opened(&self.tray, &self.models, &self.overlay, window, cx);
        self.message_box
            .update(cx, |b, cx| b.refresh_autocomplete(window, cx));
    }

    /// Whether the lock of the conversation is another one than the box
    /// shows.
    pub(super) fn lock_moved(&self, cx: &App) -> bool {
        let place = self.message_box.read(cx).place();
        self.posting.moved(&self.models, place, cx)
    }

    /// Locks or opens the box for the conversation in `pane`. While it is
    /// locked the placeholder is the reason, and the answer is true. `again`
    /// runs when the reason may have changed on its own.
    pub(super) fn lock<V: 'static>(
        &mut self,
        pane: Option<&Entity<Conversation>>,
        again: fn(&mut V, &mut Window, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> bool {
        let place = self.message_box.read(cx).place();
        let was_locked = self.posting.locked();
        let moved = self.lock_moved(cx);
        let reason = (self.posting).refresh(&self.models, place, &self.composer, again, window, cx);
        // What the messages take, such as a reaction, changes with it.
        if let Some(pane) = pane.filter(|_| moved) {
            let list = pane.read(cx).list().clone();
            list.update(cx, |_, cx| cx.notify());
        }
        let Some(reason) = reason else {
            return false;
        };
        if !was_locked {
            self.message_box.update(cx, MessageBox::close_list);
        }
        self.set_placeholder(reason, window, cx);
        true
    }

    pub(super) fn set_placeholder(&self, text: Text, window: &mut Window, cx: &mut App) {
        self.tray
            .update(cx, |t, cx| t.set_placeholder(text, window, cx));
    }

    /// Sends the composer's text to the conversation in `pane` (Enter).
    pub(super) fn send(
        &mut self,
        pane: Option<&Entity<Conversation>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.posting.locked() {
            return;
        }
        let tray = self.tray.clone();
        if (self.message_box).update(cx, |b, cx| b.send(&tray, window, cx)) {
            if let Some(pane) = pane {
                pane.update(cx, Conversation::show_sent);
            }
            self.own_typing.put("");
        }
    }
}
