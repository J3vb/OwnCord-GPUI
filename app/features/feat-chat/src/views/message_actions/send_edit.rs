//! An edit on its way to the server, and what happens to its text when the
//! server does not take it.

use std::sync::Arc;

use gpui::{App, Context, WeakEntity, Window};
use owncord_client::types::{
    ActionOutcome, ChannelId, MessageAction, MessageId, MessageRow, SessionId,
};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::ViewModels;

use super::super::shell::ServerShell;

/// An edit the server did not take, or did not answer (`unconfirmed`).
struct NotTaken {
    session: SessionId,
    message: MessageId,
    /// The message as it was edited.
    row: Arc<MessageRow>,
    content: String,
    /// Its place among the edits sent, as `ServerShell::sent_edit` has it.
    sent: Option<(u64, ChannelId)>,
    unconfirmed: bool,
}

impl NotTaken {
    /// The reader has moved on, or the window is gone: the text is there at
    /// the next edit of the message, and a notice says why. Nothing is kept
    /// for a server that was left.
    fn keep(self, models: &WeakEntity<ViewModels>, cx: &mut App) {
        let Some(m) = models.upgrade() else {
            return;
        };
        let m = m.read(cx);
        let servers = m.servers.read(cx).entries();
        if !servers.iter().any(|e| e.session == Some(self.session)) {
            return;
        }
        let drafts = m.drafts.clone();
        let base = self.row.content.to_string();
        drafts.update(cx, |d, _| {
            d.keep_edit(self.session, self.message, base, self.content);
        });
        let key = if self.unconfirmed {
            Key::ToastEditUnconfirmed
        } else {
            Key::ToastEditFailed
        };
        Toast::new(ToastKind::Error, Text::new(key)).show(cx);
    }
}

impl ServerShell {
    /// Sends an edit. When the server does not take it, the field opens
    /// again with the text, unless the reader has moved on (another server
    /// or channel, another edit, the message is gone).
    pub(super) fn send_edit(
        &mut self,
        row: Arc<MessageRow>,
        message: MessageId,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session(cx) else {
            return;
        };
        self.edits_sent = self.edits_sent.wrapping_add(1);
        let sent = Some((self.edits_sent, row.channel));
        self.sent_edit = sent;
        let answer = self.chat.message_action(
            session,
            row.channel,
            message,
            MessageAction::Edit {
                content: content.clone(),
            },
            cx,
        );
        let models = self.models.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let unconfirmed = match answer.await {
                Some(ActionOutcome::Unconfirmed) => true,
                Some(ActionOutcome::Refused(_) | ActionOutcome::NotSent) => false,
                _ => return,
            };
            let edit = NotTaken {
                session,
                message,
                row,
                content,
                sent,
                unconfirmed,
            };
            let settled = this.update_in(cx, |s, window, cx| s.edit_again(&edit, window, cx));
            if !settled.unwrap_or(false) {
                (**cx).update(|cx| edit.keep(&models, cx));
            }
        })
        .detach();
    }

    /// Opens the field again with `edit`; whether nothing is left to do for
    /// it.
    fn edit_again(&mut self, edit: &NotTaken, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown = self
            .shown(edit.row.channel, cx)
            .filter(|_| self.session(cx) == Some(edit.session));
        let now = shown.as_ref().and_then(|p| {
            let window = p.list.read(cx).window().read(cx);
            let row = window.row_by_id(edit.message)?;
            Some(row.row.content.to_string())
        });
        // An unconfirmed edit may have arrived all the same.
        if edit.unconfirmed && now.as_ref() == Some(&edit.content) {
            return true;
        }
        let shown = shown.filter(|_| now.is_some() && self.sent_edit == edit.sent);
        let Some(shown) = shown else {
            return false;
        };
        // Text being written keeps the focus, and so do the settings.
        let composer = shown.message_box.read(cx).composer.clone();
        let writing = !composer.value(cx).is_empty();
        let settings = self
            .under_settings(cx)
            .then(|| window.focused(cx))
            .flatten();
        self.open_edit(&edit.row, &edit.content, window, cx);
        if let Some(e) = self.editing.as_mut() {
            e.error = Some(Text::new(if edit.unconfirmed {
                Key::EditUnconfirmed
            } else {
                Key::EditFailed
            }));
        }
        if let Some(focus) = settings {
            window.focus(&focus, cx);
        } else if writing {
            (shown.message_box).update(cx, |b, cx| b.focus_box(window, cx));
        }
        self.remeasure_edited(cx);
        cx.notify();
        true
    }
}
