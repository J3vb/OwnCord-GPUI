//! Shows a thread in the panel, or nothing.

use std::rc::Rc;

use gpui::{AppContext as _, Context, Window};
use owncord_client::types::{ChannelId, SessionId, WindowKey};
use owncord_viewmodel::{DraftKey, ShownAgain};

use super::super::cached;
use super::super::conversation::{Conversation, ConversationEvent, ConversationParts};
use super::super::opened_focus::focus_opened;
use super::super::upload_tray::Pane;
use super::{OpenThread, Starter, StarterOpen, ThreadPanel};

impl ThreadPanel {
    pub(super) fn show(
        &mut self,
        target: Option<(SessionId, ChannelId)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_focus = self.composer.is_focused(window, cx);
        self.park_draft(window, cx);
        self.drag = None;
        self.starter = Starter::Unread;
        let Some((session, thread)) = target else {
            if had_focus {
                // Closed with the focus in it: the main composer takes it.
                let shell = self.shell.clone();
                window.defer(cx, move |window, cx| {
                    drop(shell.update(cx, |s, cx| s.focus_composer(window, cx)));
                });
            }
            return;
        };
        let parts = ConversationParts {
            models: self.models.clone(),
            chat: Rc::clone(&self.chat),
            session,
            channel: thread,
            pane: Pane::Thread,
            names: Rc::clone(&self.names),
            today: Rc::clone(&self.today),
            shell: self.shell.clone(),
        };
        let pane = cx.new(|cx| Conversation::new(parts, cx));
        let reading = cx.subscribe(&pane, |this, _, ev, cx| {
            let ConversationEvent::Reading(on) = ev;
            this.set_at_bottom(*on, cx);
        });
        self.set_at_bottom(pane.read(cx).reading(), cx);
        let list = pane.read(cx).list().clone();
        let reply = cached::follow_reply(&self.message_box, list.entity_id(), cx);
        // The parent's rows can let go of the starter while it is shown here.
        let m = self.models.read(cx);
        let row = m.threads.read(cx).get(session, thread);
        let parent = row.and_then(|t| m.open_window(WindowKey(t.parent)).cloned());
        let starter = parent.map(|p| cx.observe(&p, |this, _, cx| this.read_starter(cx)));
        self.open = Some(OpenThread {
            session,
            thread,
            list,
            pane,
            starter_open: StarterOpen::default(),
            shown_again: ShownAgain::default(),
            _reading: reading,
            _reply: reply,
            _starter: starter,
        });
        let key = DraftKey {
            session,
            channel: thread,
        };
        self.tray.update(cx, |t, cx| t.show(Some(key), window, cx));
        let draft = (self.message_box).update(cx, |b, cx| b.enter(session, thread, window, cx));
        self.own_typing.put(&draft);
        self.update_placeholder(window, cx);
        focus_opened(&self.tray, &self.models, &self.overlay, window, cx);
        self.read_starter(cx);
    }
}
