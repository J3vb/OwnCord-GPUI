//! Runs a message action and follows its answer.

use gpui::Context;
use owncord_client::types::{ActionOutcome, ChannelId, MessageAction, MessageId, SessionId};
use owncord_ui::{Key, Text, Toast, ToastKind};

use super::super::conversation::Conversation;
use super::super::shell::ServerShell;
use super::{Acted, outcome_toast};

impl ServerShell {
    /// Runs `f` in every open conversation that shows `channel`.
    fn in_conversations(
        &self,
        channel: ChannelId,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Conversation, &mut Context<Conversation>),
    ) {
        let main = self.open.as_ref().filter(|o| o.channel == channel);
        let shown = [
            main.map(|o| o.pane.clone()),
            self.dock.read(cx).conversation(channel).cloned(),
            self.thread_panel.read(cx).conversation(channel).cloned(),
        ];
        for pane in shown.into_iter().flatten() {
            pane.update(cx, &f);
        }
    }

    pub(in super::super) fn act(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.session(cx) else {
            return;
        };
        let acted = Acted::of(&action);
        // One pin or unpin of a message at a time: a second press while the
        // first is on its way asks for nothing.
        let pins = matches!(acted, Acted::Pin(_));
        if pins && !self.pinning.insert((session, message)) {
            return;
        }
        let marks = action == MessageAction::MarkUnread;
        if marks {
            self.in_conversations(channel, cx, |c, cx| c.mark_unread(message, cx));
        }
        let answer = self
            .chat
            .message_action(session, channel, message, action, cx);
        cx.spawn(async move |this, cx| {
            let outcome = answer.await;
            let said = this.update(cx, |s, cx| {
                if pins {
                    s.pinning.remove(&(session, message));
                }
                if marks {
                    let done = outcome == Some(ActionOutcome::Done);
                    s.in_conversations(channel, cx, |c, cx| c.marked_unread(message, done, cx));
                }
                let toast = outcome.and_then(|o| outcome_toast(acted, o));
                s.say_here(session, toast, cx);
            });
            drop(said);
        })
        .detach();
    }

    /// An answer for a server no longer on screen says nothing here.
    fn say_here(
        &self,
        session: SessionId,
        toast: Option<(ToastKind, Key)>,
        cx: &mut Context<Self>,
    ) {
        if let Some((kind, key)) = toast
            && self.session(cx) == Some(session)
        {
            Toast::new(kind, Text::new(key)).show(cx);
        }
    }
}
