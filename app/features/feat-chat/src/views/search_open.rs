//! What a picked search result or a link to a message opens: the channel at
//! the message, or the thread beside its channel.

use gpui::{App, Context, Window};
use owncord_client::types::{ChannelId, JumpLanding, MessageId, SessionId, WindowKey};
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{Key, Text};

use super::shell::ServerShell;

/// A message in a thread to open, once the thread is known: a search hit or
/// a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ThreadHit {
    pub(crate) session: SessionId,
    /// The channel in the main pane when it was asked for: a reader who went
    /// elsewhere meanwhile is left there.
    pub(crate) from: Option<ChannelId>,
    pub(crate) thread: ChannelId,
    pub(crate) message: MessageId,
}

impl ServerShell {
    /// Opens hit `index` (Enter or a click): the channel opens and the
    /// list jumps to the message, or the thread opens beside its channel.
    /// The window stays, with the keyboard in its field.
    pub(crate) fn open_hit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.search_window.as_mut() else {
            return;
        };
        let Some(hit) = p.results.hits().get(index).cloned() else {
            return;
        };
        p.pick = index;
        let session = p.session;
        // A newer pick wins over one whose thread is still being read.
        self.pending_hit = None;
        let channel = hit.thread_parent_id.unwrap_or(hit.channel_id);
        let m = self.models.read(cx);
        // Deleted or hidden since the search ran.
        if m.shown_tree().read(cx).session() == Some(session)
            && m.shown_tree().read(cx).channel(channel).is_none()
            && !m.direct.read(cx).is_dm(session, channel)
        {
            Toast::new(ToastKind::Info, Text::new(Key::JumpChannelGone)).show(cx);
            cx.notify();
            return;
        }
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_channel(session, channel) {
                cx.notify();
            }
        });
        if hit.thread_parent_id.is_none() {
            self.chat
                .jump_to_message(session, WindowKey(channel), hit.message_id, cx);
        } else {
            self.open_thread_hit(
                ThreadHit {
                    session,
                    from: Some(channel),
                    thread: hit.channel_id,
                    message: hit.message_id,
                },
                cx,
            );
        }
        Self::keep_searching(window, cx);
        cx.notify();
    }

    /// Gives the search field the keyboard once the chat has followed, which
    /// takes it.
    pub(super) fn keep_searching(window: &Window, cx: &mut Context<Self>) {
        cx.defer_in(window, |this, window, cx| {
            if this.search_window.is_some() {
                this.search.focus(window, cx);
            }
        });
    }

    /// Opens the thread of `hit` at its message; a thread that is not known
    /// (an old, archived one) is read first.
    pub(crate) fn open_thread_hit(&mut self, hit: ThreadHit, cx: &mut Context<Self>) {
        self.pending_hit = Some(hit);
        self.open_pending_hit(cx);
        if self.pending_hit.is_none() {
            return;
        }
        let answer = self.chat.load_thread(hit.session, hit.thread, cx);
        cx.spawn(async move |this, cx| {
            let landing = answer.await;
            let done = this.update(cx, |s, cx| {
                if s.pending_hit != Some(hit) {
                    return;
                }
                if landing != JumpLanding::Found {
                    s.pending_hit = None;
                    jump_notice(landing, cx);
                }
            });
            drop(done);
        })
        .detach();
    }

    /// Opens the thread hit waited for, if its thread has arrived; drops the
    /// wait when its channel is no longer shown.
    pub(crate) fn open_pending_hit(&mut self, cx: &mut Context<Self>) {
        let Some(hit) = self.pending_hit else {
            return;
        };
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        if (nav.session(), nav.main_channel()) != (Some(hit.session), hit.from) {
            self.pending_hit = None;
            return;
        }
        if m.threads.read(cx).get(hit.session, hit.thread).is_some() {
            self.pending_hit = None;
            self.jump_to(hit.thread, hit.message, cx);
        }
    }
}

/// Says why a jump to a message did not land.
pub(crate) fn jump_notice(landing: JumpLanding, cx: &mut App) {
    let (kind, why) = match landing {
        JumpLanding::Found => return,
        JumpLanding::Gone => (ToastKind::Info, Key::JumpGone),
        JumpLanding::Failed => (ToastKind::Error, Key::JumpFailed),
    };
    Toast::new(kind, Text::new(why)).show(cx);
}
