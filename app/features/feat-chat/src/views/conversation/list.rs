//! The list of a conversation: its rows, how close they stand, and what
//! draws them again besides the messages themselves.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{AppContext as _, Context, Entity, Subscription};
use owncord_client::types::WindowKey;
use owncord_services::{Clips, Downloads, Pictures, uploads};
use owncord_ui::message_row::RowLook;
use owncord_ui::{MessageList, MessageListEvent, Theme};

use super::super::messages::{Revealed, RowContext, row_renderer, start_view};
use super::super::rich::RelativeClock;
use super::super::upload_tray::Pane;
use super::{Conversation, ConversationParts, NewLine};

/// The list with the messages of a conversation, its NEW line at `line`.
pub(super) fn new_list(
    parts: &ConversationParts,
    line: &NewLine,
    cx: &mut Context<Conversation>,
) -> Entity<MessageList> {
    let (models, channel) = (parts.models.clone(), parts.channel);
    let entity = models.update(cx, |m, cx| m.window(WindowKey(channel), cx));
    let look: Rc<Cell<RowLook>> = Rc::default();
    let render_row = row_renderer(RowContext {
        today: Rc::clone(&parts.today),
        window: entity.clone(),
        models: parts.models.clone(),
        shell: parts.shell.clone(),
        revealed: Revealed::default(),
        names: Rc::clone(&parts.names),
        line: Rc::clone(line),
        clock: RelativeClock::default(),
        session: parts.session,
        pressed_link: Rc::default(),
        look: Rc::clone(&look),
        quotes: Default::default(),
        plans: Default::default(),
    });
    let space = Theme::of(cx).space;
    let main = parts.pane == Pane::Main;
    let padding = if main { space.s4 } else { space.s3 };
    // A thread starts with its first message, which the panel draws.
    let start = (parts.pane != Pane::Thread).then(|| Rc::new(start_view(models, channel)));
    cx.new(|cx| {
        let mut l = MessageList::new(entity, render_row, cx);
        l.follow_density(look, main, cx);
        l.set_bottom_padding(padding, cx);
        if let Some(start) = start {
            l.set_start_view(start, cx);
        }
        l
    })
}

/// What `list` shows besides its messages, which draws it again: a picture
/// that finished loading, a download's or an upload's progress and a playing
/// clip.
pub(super) fn redraws(
    parts: &ConversationParts,
    list: &Entity<MessageList>,
    cx: &mut Context<Conversation>,
) -> Vec<Subscription> {
    let id = list.entity_id();
    let mut subs = Vec::new();
    if let Some(tick) = Pictures::tick(cx) {
        subs.push(cx.observe(&tick, move |_, _, cx| gpui::App::notify(cx, id)));
    }
    if let Some(jobs) = Downloads::jobs(cx) {
        subs.push(cx.observe(&jobs, move |_, _, cx| gpui::App::notify(cx, id)));
    }
    subs.extend(Clips::follow_rows(list, (parts.session, parts.channel), cx));
    subs.extend(uploads::follow_rows(list, cx));
    subs
}

impl Conversation {
    /// The list of messages.
    pub(crate) fn list(&self) -> &Entity<MessageList> {
        &self.list
    }

    /// Turns what the list asks for into client commands, and tells the
    /// shell of a jump.
    pub(super) fn on_list(&mut self, ev: MessageListEvent, cx: &mut Context<Self>) {
        let p = &self.parts;
        let (session, channel, w) = (p.session, p.channel, WindowKey(p.channel));
        match ev {
            MessageListEvent::NeedOlder => p.chat.load_older(session, w, cx),
            MessageListEvent::NeedNewer => p.chat.load_newer(session, w, cx),
            MessageListEvent::AtLiveEdge => p.chat.release_history(session, w, cx),
            MessageListEvent::Jumped { message, landing } => {
                let shell = p.shell.clone();
                drop(shell.update(cx, |s, cx| s.jumped(channel, message, landing, cx)));
            }
            MessageListEvent::AtBottom(_) => {
                self.set_reading(cx);
                self.follow(cx);
            }
            MessageListEvent::Away(_) => cx.notify(),
            MessageListEvent::Seen(id) => {
                self.seen = self.seen.max(Some(id));
                self.mark_later(cx);
            }
            // For the edit in that row.
            MessageListEvent::HeldRowGone { .. } => {}
        }
    }
}
