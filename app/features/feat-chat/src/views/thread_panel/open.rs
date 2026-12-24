//! Shows a thread in the panel, or nothing.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{AppContext as _, Context, Entity, Subscription, Window};
use owncord_client::types::{ChannelId, SessionId, WindowKey};
use owncord_ui::message_row::RowLook;
use owncord_ui::{MessageList, MessageListEvent, Theme};
use owncord_viewmodel::{DraftKey, ShownAgain};

use super::super::cached;
use super::super::conversation::{Conversation, ConversationEvent, ConversationParts, NewLine};
use super::super::messages::{Revealed, RowContext, row_renderer};
use super::super::opened_focus::focus_opened;
use super::super::rich::RelativeClock;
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
        let line = NewLine::default();
        let list = self.list_of(session, thread, &line, cx);
        let events = cx.subscribe(&list, move |this, _, ev: &MessageListEvent, cx| {
            this.on_list(session, thread, *ev, cx);
        });
        let parts = ConversationParts {
            models: self.models.clone(),
            chat: Rc::clone(&self.chat),
            session,
            channel: thread,
            list: list.clone(),
            line,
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
        let mut media = self.redraws(session, thread, &list, cx);
        let reply = cached::follow_reply(&self.message_box, list.entity_id(), cx);
        media.push(reply);
        self.open = Some(OpenThread {
            session,
            thread,
            list,
            pane,
            starter_open: StarterOpen::default(),
            shown_again: ShownAgain::default(),
            _reading: reading,
            _events: events,
            _media: media,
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

    /// The list with the replies of `thread`.
    fn list_of(
        &self,
        session: SessionId,
        thread: ChannelId,
        line: &NewLine,
        cx: &mut Context<Self>,
    ) -> Entity<MessageList> {
        let entity = (self.models).update(cx, |m, cx| m.window(WindowKey(thread), cx));
        let look: Rc<Cell<RowLook>> = Rc::default();
        let render_row = row_renderer(RowContext {
            today: Rc::clone(&self.today),
            models: self.models.clone(),
            shell: self.shell.clone(),
            revealed: Revealed::default(),
            names: Rc::clone(&self.names),
            line: Rc::clone(line),
            clock: RelativeClock::default(),
            session,
            look: Rc::clone(&look),
            quotes: Default::default(),
            plans: Default::default(),
            window: entity.clone(),
            pressed_link: Rc::default(),
        });
        let padding = Theme::of(cx).space.s3;
        cx.new(|cx| {
            let mut l = MessageList::new(entity, render_row, cx);
            l.follow_density(look, false, cx);
            l.set_bottom_padding(padding, cx);
            l
        })
    }

    fn on_list(
        &self,
        session: SessionId,
        thread: ChannelId,
        ev: MessageListEvent,
        cx: &mut Context<Self>,
    ) {
        let w = WindowKey(thread);
        match ev {
            MessageListEvent::NeedOlder => self.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => self.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => self.chat.release_history(session, w, cx),
            MessageListEvent::Jumped { message, landing } => {
                let done = self
                    .shell
                    .update(cx, |s, cx| s.jumped(thread, message, landing, cx));
                drop(done);
            }
            // The conversation's own view follows the rest.
            _ => {}
        }
    }

    /// What `list` shows besides its rows: pictures, downloads, clips and
    /// the first message of the thread.
    fn redraws(
        &self,
        session: SessionId,
        thread: ChannelId,
        list: &Entity<MessageList>,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        let mut media = Vec::new();
        let redraw = |list: &Entity<MessageList>| {
            let list = list.downgrade();
            move |cx: &mut Context<Self>| drop(list.update(cx, |_, cx| cx.notify()))
        };
        if let Some(tick) = owncord_services::Pictures::tick(cx) {
            let redraw = redraw(list);
            media.push(cx.observe(&tick, move |_, _, cx| redraw(cx)));
        }
        if let Some(jobs) = owncord_services::Downloads::jobs(cx) {
            let redraw = redraw(list);
            media.push(cx.observe(&jobs, move |_, _, cx| redraw(cx)));
        }
        media.extend(owncord_services::Clips::follow_rows(
            list,
            (session, thread),
            cx,
        ));
        media.extend(owncord_services::uploads::follow_rows(list, cx));
        // The parent's rows can let go of the starter while it is shown here.
        let m = self.models.read(cx);
        let row = m.threads.read(cx).get(session, thread);
        let parent = row.and_then(|t| m.open_window(WindowKey(t.parent)).cloned());
        if let Some(parent) = parent {
            media.push(cx.observe(&parent, |this, _, cx| this.read_starter(cx)));
        }
        media
    }
}
