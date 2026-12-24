//! Reducers for reactions, pins and bulk deletes, and the rechecks that
//! keep reaction totals exact while history pages are in flight.
//!
//! A `reaction_update` is a change, not a total. A page read before the
//! change and applied after it would miss it, and one read after would
//! count it twice if the change were replayed onto it. So, numbered with the
//! edits (see `Window::recent_edits`):
//!
//! - the viewer's own changes and pins are replayed onto what a page
//!   brings: both are idempotent (a pin is a state, and the viewer's
//!   reaction is matched through the row's `me` flag);
//! - another user's change to a row a page brings is not replayed: that row
//!   is read again ([`RecheckTicket`]) once the page lands, until a read
//!   completes with no such change while it ran.

use std::sync::Arc;

use owncord_proto::MessageId;
use owncord_proto::payloads::{
    ChatBulkDeleted, ChatDeleted, ChatPinned, MessagePage, ReactionAction, ReactionUpdate,
};

use super::{DomainState, Window};
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::MessageRow;

/// Pin and reaction changes remembered per window.
const RECENT_MARKS: usize = 512;
/// Rows read again per window at once; a busier page keeps the totals it
/// brought until the next revalidation.
const MAX_RECHECKS: usize = 32;
/// Reads of one row before its totals are taken as they stand.
const MAX_RECHECK_ATTEMPTS: u8 = 3;

/// A pin or reaction change, kept for pages in flight.
#[derive(Debug, Clone)]
pub(super) enum Mark {
    /// The new pin state.
    Pin(bool),
    /// The viewer's own reaction change.
    Own(Arc<str>, ReactionAction),
    /// Another user's reaction change.
    Other,
}

/// A started re-read of one row's reactions and pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecheckTicket {
    /// The window.
    pub window: WindowKey,
    /// The row.
    pub message: MessageId,
    /// The window's change number when the read started.
    from: u64,
    /// The window's revalidation when the read started: a read from before
    /// a resync knows nothing of what the gap missed.
    generation: u64,
    /// Reads of this row so far, this one included.
    attempt: u8,
}

impl RecheckTicket {
    /// Reads of this row so far, this one included.
    pub fn attempt(&self) -> u8 {
        self.attempt
    }
}

impl Window {
    fn remember_mark(&mut self, id: MessageId, mark: Mark) {
        if self.recent_marks.len() >= RECENT_MARKS {
            self.recent_marks.pop_front();
        }
        self.recent_marks.push_back((self.edit_seq, id, mark));
        self.edit_seq = self.edit_seq.wrapping_add(1);
    }

    /// The row with the pins and own reaction changes numbered `from` or
    /// later applied.
    pub(super) fn with_marks_since(&self, from: u64, mut row: MessageRow) -> MessageRow {
        let Some(id) = row.server_id() else {
            return row;
        };
        for (_, _, mark) in self
            .recent_marks
            .iter()
            .filter(|(n, m, _)| *n >= from && *m == id)
        {
            match mark {
                Mark::Pin(p) => row.pinned = *p,
                Mark::Own(emoji, action) => {
                    row.apply_reaction(emoji, *action, true);
                }
                Mark::Other => {}
            }
        }
        row
    }

    fn other_since(&self, from: u64, id: MessageId) -> bool {
        self.recent_marks
            .iter()
            .any(|(n, m, mark)| *n >= from && *m == id && matches!(mark, Mark::Other))
    }

    /// Queues a re-read of each of `ids` that another user reacted to since
    /// change `from`.
    /// When the changes since `from` no longer all fit in memory, every row
    /// is uncertain.
    pub(super) fn note_rechecks(&mut self, from: u64, ids: impl Iterator<Item = MessageId>) {
        let forgot = self.recent_marks.len() >= RECENT_MARKS
            && self.recent_marks.front().is_some_and(|(n, _, _)| *n > from);
        for id in ids {
            if self.rechecks.len() >= MAX_RECHECKS {
                break;
            }
            if forgot || self.other_since(from, id) {
                self.rechecks.insert(id);
            }
        }
    }

    fn pin_since(&self, from: u64, id: MessageId) -> bool {
        self.recent_marks
            .iter()
            .any(|(n, m, mark)| *n >= from && *m == id && matches!(mark, Mark::Pin(_)))
    }

    /// Whether message `id` may be pinned: its loaded or held row says so,
    /// or neither is here to ask and it is not known deleted (a pins list
    /// may still show it).
    pub(super) fn maybe_pinned(&self, id: MessageId) -> bool {
        match self.rows.get(&id).or_else(|| self.held_live.get(&id)) {
            Some(row) => row.pinned,
            None => !self.recent_deletes.contains(&id),
        }
    }

    /// Applies `f` to the row `id`, loaded or held; the replaced loaded row
    /// when it changed.
    pub(super) fn change_row(
        &mut self,
        id: MessageId,
        f: impl Fn(&mut MessageRow) -> bool,
    ) -> Option<Arc<MessageRow>> {
        if let Some(held) = self.held_live.get_mut(&id) {
            let mut row = (**held).clone();
            if f(&mut row) {
                *held = Arc::new(row);
            }
        }
        let old = self.rows.get(&id)?;
        let mut row = (**old).clone();
        if !f(&mut row) || row == **old {
            return None;
        }
        let row = Arc::new(row);
        self.rows.insert(id, Arc::clone(&row));
        Some(row)
    }
}

impl Window {
    /// Redacts the reply snippets of the rows replying to `parent`.
    pub(super) fn redact_replies_to(&mut self, w: WindowKey, parent: MessageId) -> Vec<DeltaKind> {
        self.change_replies_to(w, parent, |row| row.redact_reply(parent))
    }

    /// Shows `parent`'s new text in the snippets of its replies.
    pub(super) fn refresh_replies_to(
        &mut self,
        w: WindowKey,
        parent: MessageId,
        content: &str,
    ) -> Vec<DeltaKind> {
        self.change_replies_to(w, parent, |row| row.refresh_reply(parent, content))
    }

    fn change_replies_to(
        &mut self,
        w: WindowKey,
        parent: MessageId,
        change: impl Fn(&mut MessageRow) -> bool,
    ) -> Vec<DeltaKind> {
        let points = |row: &MessageRow| row.reply.as_ref().is_some_and(|r| r.id == parent);
        for held in self.held_live.values_mut() {
            if points(held) {
                let mut row = (**held).clone();
                if change(&mut row) {
                    *held = Arc::new(row);
                }
            }
        }
        let mut out = Vec::new();
        for row in self.rows.values_mut() {
            if points(row) {
                let mut next = (**row).clone();
                if change(&mut next) {
                    *row = Arc::new(next);
                    out.push(DeltaKind::MessageReplaced {
                        window: w,
                        row: Arc::clone(row),
                    });
                }
            }
        }
        out
    }
}

fn replaced(window: WindowKey, row: Option<Arc<MessageRow>>) -> Vec<DeltaKind> {
    row.map(|row| DeltaKind::MessageReplaced { window, row })
        .into_iter()
        .collect()
}

impl DomainState {
    /// `reaction_update`. The viewer's own change applies once whether it
    /// is the echo of an optimistic change or comes from another device.
    /// (nothing for a change this build does not know).
    pub fn apply_reaction_update(&mut self, r: &ReactionUpdate) -> Vec<DeltaKind> {
        let Some(action) = r.action else {
            return Vec::new();
        };
        let mine = self.me.as_ref().is_some_and(|me| me.id == r.user_id);
        self.react(
            WindowKey(r.channel_id),
            r.message_id,
            &r.emoji,
            action,
            mine,
        )
    }

    /// The viewer's own reaction change, applied before the server answers
    /// (and its inverse when the server refuses it).
    pub fn apply_own_reaction(
        &mut self,
        window: WindowKey,
        message: MessageId,
        emoji: &str,
        action: ReactionAction,
    ) -> Vec<DeltaKind> {
        self.react(window, message, emoji, action, true)
    }

    /// The server refused the viewer's reaction change remembered as change
    /// `mark` (from [`DomainState::change_number`] just before
    /// [`DomainState::apply_own_reaction`]). The change is forgotten, so no
    /// page in flight replays it, and with `invert` the row shows its
    /// inverse; the inverse is not remembered (the server never had it).
    pub fn undo_own_reaction(
        &mut self,
        w: WindowKey,
        id: MessageId,
        emoji: &str,
        action: ReactionAction,
        mark: Option<u64>,
        invert: bool,
    ) -> Vec<DeltaKind> {
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if let Some(n) = mark {
            win.recent_marks.retain(|(seq, m, mk)| {
                !(*seq == n
                    && *m == id
                    && matches!(mk, Mark::Own(e, a) if &**e == emoji && *a == action))
            });
        }
        if !invert {
            return Vec::new();
        }
        let inverse = match action {
            ReactionAction::Add => ReactionAction::Remove,
            ReactionAction::Remove => ReactionAction::Add,
        };
        let row = win.change_row(id, |row| row.apply_reaction(emoji, inverse, true));
        replaced(w, row)
    }

    /// Whether the viewer's reaction `emoji` is on the loaded row `id`;
    /// `None` when the row is not loaded.
    pub fn own_reaction(&self, w: WindowKey, id: MessageId, emoji: &str) -> Option<bool> {
        let row = self.windows.get(&w)?.rows.get(&id)?;
        Some(row.reactions.iter().any(|r| &*r.emoji == emoji && r.me))
    }

    fn react(
        &mut self,
        w: WindowKey,
        id: MessageId,
        emoji: &str,
        action: ReactionAction,
        mine: bool,
    ) -> Vec<DeltaKind> {
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        let mark = if mine {
            Mark::Own(Arc::from(emoji), action)
        } else {
            Mark::Other
        };
        win.remember_mark(id, mark);
        let row = win.change_row(id, |row| row.apply_reaction(emoji, action, mine));
        replaced(w, row)
    }

    /// The change number of window `w`, to pass back with a later result.
    pub fn change_number(&self, w: WindowKey) -> Option<u64> {
        self.windows.get(&w).map(|win| win.edit_seq)
    }

    /// The viewer's own pin call succeeded. It started at change `since`:
    /// a pin change seen since then (its own broadcast, or someone else's
    /// later one) already stands, so this applies only when none came.
    pub fn apply_own_pin(&mut self, p: &ChatPinned, since: Option<u64>) -> Vec<DeltaKind> {
        let seen = since.is_some_and(|from| {
            self.windows
                .get(&WindowKey(p.channel_id))
                .is_some_and(|win| win.pin_since(from, p.message_id))
        });
        if seen {
            return Vec::new();
        }
        self.apply_chat_pinned(p)
    }

    /// Reads row `id` of window `w` again (its totals may be off: a
    /// refused or unanswered change, a replayed one). Started by the next
    /// [`DomainState::take_rechecks`].
    pub fn queue_recheck(&mut self, w: WindowKey, id: MessageId) {
        if let Some(win) = self.windows.get_mut(&w)
            && (win.rows.contains_key(&id) || win.held_live.contains_key(&id))
            && win.rechecks.len() < MAX_RECHECKS
        {
            win.rechecks.insert(id);
        }
    }

    /// `chat_pinned`, or a pin the viewer's own REST call made.
    pub fn apply_chat_pinned(&mut self, p: &ChatPinned) -> Vec<DeltaKind> {
        let w = WindowKey(p.channel_id);
        let mut out = Vec::new();
        if let Some(win) = self.windows.get_mut(&w) {
            win.remember_mark(p.message_id, Mark::Pin(p.pinned));
            let row = win.change_row(p.message_id, |row| {
                let changed = row.pinned != p.pinned;
                row.pinned = p.pinned;
                changed
            });
            out = replaced(w, row);
        }
        out.push(DeltaKind::PinsChanged {
            channel: p.channel_id,
        });
        out
    }

    /// `chat_bulk_deleted`: each id as a `chat_deleted`, saying once that
    /// the pins changed.
    pub fn apply_chat_bulk_deleted(&mut self, b: &ChatBulkDeleted) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut pins = false;
        for id in &b.ids {
            for d in self.apply_chat_deleted(&ChatDeleted {
                message_id: *id,
                channel_id: b.channel_id,
            }) {
                match d {
                    DeltaKind::PinsChanged { .. } => pins = true,
                    d => out.push(d),
                }
            }
        }
        if pins {
            out.push(DeltaKind::PinsChanged {
                channel: b.channel_id,
            });
        }
        out
    }

    /// The rows to read again, as started reads.
    pub fn take_rechecks(&mut self) -> Vec<RecheckTicket> {
        let mut out = Vec::new();
        for (w, win) in &mut self.windows {
            for id in std::mem::take(&mut win.rechecks) {
                out.push(RecheckTicket {
                    window: *w,
                    message: id,
                    from: win.edit_seq,
                    generation: win.fetch_gen,
                    attempt: 1,
                });
            }
        }
        out
    }

    /// Applies a re-read row's reactions and pin. Returns the deltas and,
    /// when another user reacted to it while the read ran, the next read.
    pub fn finish_recheck(
        &mut self,
        ticket: RecheckTicket,
        page: Result<&MessagePage, ()>,
    ) -> (Vec<DeltaKind>, Option<RecheckTicket>) {
        let clock_offset_ms = self.clock_offset_ms;
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return (Vec::new(), None);
        };
        let again = |win: &Window| RecheckTicket {
            from: win.edit_seq,
            generation: win.fetch_gen,
            attempt: ticket.attempt.saturating_add(1),
            ..ticket
        };
        if win.fetch_gen != ticket.generation {
            let next = (ticket.attempt < MAX_RECHECK_ATTEMPTS).then(|| again(win));
            return (Vec::new(), next);
        }
        let Ok(page) = page else {
            let next = (ticket.attempt < MAX_RECHECK_ATTEMPTS).then(|| again(win));
            return (Vec::new(), next);
        };
        if win.other_since(ticket.from, ticket.message) {
            let next = (ticket.attempt < MAX_RECHECK_ATTEMPTS).then(|| again(win));
            if next.is_some() {
                return (Vec::new(), next);
            }
        }
        // Not in the page: deleted meanwhile, and its `chat_deleted` follows.
        let Some(m) = page.messages.iter().find(|m| m.id == ticket.message) else {
            return (Vec::new(), None);
        };
        let row = MessageRow::on_our_clock(m, clock_offset_ms);
        let mut fresh = win.with_marks_since(ticket.from, row);
        win.keep_newer_poll(ticket.message, &mut fresh);
        let row = win.change_row(ticket.message, |row| {
            row.reactions = Arc::clone(&fresh.reactions);
            row.pinned = fresh.pinned;
            row.poll.clone_from(&fresh.poll);
            true
        });
        (replaced(ticket.window, row), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delta::Rev;
    use crate::rows::{Reaction, ReplySnippet};
    use crate::state::{Me, PageDir};
    use owncord_proto::payloads::ChatEdited;
    use owncord_proto::payloads::{CallLog, ChatMessage, Timestamp};
    use owncord_proto::{ChannelId, UserId};

    const CH: i64 = 5;
    const ME: i64 = 1;

    fn w() -> WindowKey {
        WindowKey(ChannelId::new(CH).unwrap())
    }

    fn mid(id: i64) -> MessageId {
        MessageId::new(id).unwrap()
    }

    /// A message with `reactions` as `(emoji, count, me)`.
    fn wire(id: i64, reactions: &[(&str, u32, bool)], pinned: bool) -> ChatMessage {
        let list: Vec<serde_json::Value> = reactions
            .iter()
            .map(|(e, c, me)| serde_json::json!({"emoji": e, "count": c, "me": me}))
            .collect();
        serde_json::from_value(serde_json::json!({
            "id": id, "channel_id": CH,
            "user": {"id": 2, "username": "u2"},
            "content": format!("m{id}"), "timestamp": "2026-12-16T00:00:00Z",
            "reactions": list, "pinned": pinned
        }))
        .unwrap()
    }

    fn page(msgs: Vec<ChatMessage>, has_more: bool) -> MessagePage {
        MessagePage {
            messages: msgs.into(),
            has_more,
        }
    }

    /// A window holding ids 101..=200, with older history above.
    fn opened() -> DomainState {
        let mut s = DomainState::new();
        s.set_me(Me {
            id: UserId::new(ME).unwrap(),
            name: Arc::from("me"),
        });
        s.open_window(w(), false);
        let t = s.begin_fetch(w()).unwrap();
        let p = page(
            (101..=200).rev().map(|i| wire(i, &[], false)).collect(),
            true,
        );
        s.finish_fetch(t, &[p], true, true, Rev(1));
        s
    }

    fn row(s: &DomainState, id: i64) -> Arc<MessageRow> {
        s.window(w()).unwrap().rows.get(&mid(id)).cloned().unwrap()
    }

    fn update(id: i64, user: i64, emoji: &str, action: ReactionAction) -> ReactionUpdate {
        ReactionUpdate {
            message_id: mid(id),
            channel_id: ChannelId::new(CH).unwrap(),
            emoji: emoji.into(),
            user_id: UserId::new(user).unwrap(),
            action: Some(action),
        }
    }

    fn chips(r: &MessageRow) -> Vec<(String, u32, bool)> {
        r.reactions
            .iter()
            .map(|Reaction { emoji, count, me }| (emoji.to_string(), *count, *me))
            .collect()
    }

    #[test]
    fn another_users_reaction_during_a_page_is_read_again_not_double_counted() {
        let mut s = opened();
        let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
        // Message 50 is above the window: the live change finds no row, and
        // nobody knows whether the page read saw it.
        assert!(
            s.apply_reaction_update(&update(50, 3, "👍", ReactionAction::Add))
                .is_empty()
        );
        let older = page(
            (1..=100)
                .rev()
                .map(|i| wire(i, if i == 50 { &[("👍", 1, false)] } else { &[] }, false))
                .collect(),
            false,
        );
        s.finish_page(t, Ok(&older));
        let checks = s.take_rechecks();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].message, mid(50));
        assert!(s.take_rechecks().is_empty());
        // A second user reacts while the re-read runs: read once more.
        s.apply_reaction_update(&update(50, 4, "👍", ReactionAction::Add));
        let truth = page(vec![wire(50, &[("👍", 2, false)], false)], false);
        let (_, next) = s.finish_recheck(checks[0], Ok(&truth));
        let next = next.unwrap();
        let (d, again) = s.finish_recheck(next, Ok(&truth));
        assert!(again.is_none());
        assert!(d.is_empty(), "the live change already made it 2");
        assert_eq!(chips(&row(&s, 50)), vec![("👍".into(), 2, false)]);
    }

    #[test]
    fn own_reactions_and_pins_during_a_page_are_replayed_once() {
        let mut s = opened();
        let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
        s.apply_own_reaction(w(), mid(60), "🎉", ReactionAction::Add);
        s.apply_chat_pinned(&ChatPinned {
            message_id: mid(60),
            channel_id: ChannelId::new(CH).unwrap(),
            pinned: true,
        });
        // Read after the reaction (it is in the page) but before the pin.
        let older = page(
            (1..=100)
                .rev()
                .map(|i| wire(i, if i == 60 { &[("🎉", 1, true)] } else { &[] }, false))
                .collect(),
            false,
        );
        s.finish_page(t, Ok(&older));
        assert!(s.take_rechecks().is_empty());
        let r = row(&s, 60);
        assert_eq!(chips(&r), vec![("🎉".into(), 1, true)]);
        assert!(r.pinned);
        // The echo of the reaction changes nothing.
        assert!(
            s.apply_reaction_update(&update(60, ME, "🎉", ReactionAction::Add))
                .is_empty()
        );
    }

    #[test]
    fn a_bulk_delete_removes_each_loaded_row() {
        let mut s = opened();
        let d = s.apply_chat_bulk_deleted(&ChatBulkDeleted {
            channel_id: ChannelId::new(CH).unwrap(),
            ids: vec![mid(200), mid(150), mid(7)],
        });
        assert_eq!(d.len(), 4, "also for the one not loaded");
        assert_eq!(
            d[3],
            DeltaKind::PinsChanged {
                channel: ChannelId::new(CH).unwrap()
            },
            "once, for the two not loaded"
        );
        assert!(!s.window(w()).unwrap().rows.contains_key(&mid(150)));
    }

    #[test]
    fn reaction_counts_follow_add_and_remove_from_several_users() {
        let mut s = opened();
        s.apply_reaction_update(&update(150, 3, "👍", ReactionAction::Add));
        s.apply_own_reaction(w(), mid(150), "👍", ReactionAction::Add);
        s.apply_reaction_update(&update(150, 4, "❤️", ReactionAction::Add));
        assert_eq!(
            chips(&row(&s, 150)),
            vec![("👍".into(), 2, true), ("❤️".into(), 1, false)]
        );
        s.apply_reaction_update(&update(150, 3, "👍", ReactionAction::Remove));
        s.apply_own_reaction(w(), mid(150), "👍", ReactionAction::Remove);
        assert_eq!(chips(&row(&s, 150)), vec![("❤️".into(), 1, false)]);
        assert_eq!(s.own_reaction(w(), mid(150), "👍"), Some(false));
        assert_eq!(s.own_reaction(w(), mid(5), "👍"), None);
    }

    #[test]
    fn deleting_a_parent_redacts_the_snippets_of_its_replies() {
        let mut s = DomainState::new();
        s.set_me(Me {
            id: UserId::new(ME).unwrap(),
            name: Arc::from("me"),
        });
        s.open_window(w(), false);
        let t = s.begin_fetch(w()).unwrap();
        let reply: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": 12, "channel_id": CH,
            "user": {"id": 2, "username": "u2"},
            "content": "yes", "timestamp": "2026-12-16T00:00:00Z",
            "reply_to": 11,
            "referenced_message": {
                "id": 11, "user": {"id": 3, "username": "u3"},
                "content": "secret plan", "deleted": false, "has_attachments": false
            }
        }))
        .unwrap();
        let p = page(vec![reply, wire(11, &[], false)], false);
        s.finish_fetch(t, &[p], true, true, Rev(1));
        assert!(matches!(
            row(&s, 12).reply.as_ref().unwrap().snippet,
            Some(ReplySnippet::Live { .. })
        ));

        // Editing the parent refreshes the snippet, cut to 100 characters.
        let long = "é".repeat(150);
        let d = s.apply_chat_edited(&ChatEdited {
            message_id: mid(11),
            channel_id: ChannelId::new(CH).unwrap(),
            content: long,
            edited_at: None,
            attachments: None,
            call: None,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            mentions_everyone: false,
            mentions_here: false,
        });
        assert_eq!(d.len(), 2, "the parent and its reply change");
        match &row(&s, 12).reply.as_ref().unwrap().snippet {
            Some(ReplySnippet::Live { text, .. }) => assert_eq!(text.chars().count(), 100),
            _ => panic!("expected a live snippet"),
        }

        let d = s.apply_chat_deleted(&ChatDeleted {
            message_id: mid(11),
            channel_id: ChannelId::new(CH).unwrap(),
        });
        assert!(
            d.iter()
                .any(|k| matches!(k, DeltaKind::MessageRemoved { .. }))
        );
        assert!(
            d.iter()
                .any(|k| matches!(k, DeltaKind::MessageReplaced { .. }))
        );
        let r = row(&s, 12);
        let reply = r.reply.as_ref().unwrap();
        assert_eq!(reply.id, mid(11));
        assert_eq!(reply.snippet, Some(ReplySnippet::Deleted));

        // A second delete of the same parent changes nothing.
        let again = s.apply_chat_deleted(&ChatDeleted {
            message_id: mid(11),
            channel_id: ChannelId::new(CH).unwrap(),
        });
        assert!(again.is_empty());
    }

    #[test]
    fn an_own_pin_result_yields_to_a_pin_change_seen_since_it_started() {
        let mut s = opened();
        let pin = |pinned| ChatPinned {
            message_id: mid(150),
            channel_id: ChannelId::new(CH).unwrap(),
            pinned,
        };
        // Started, then someone else unpinned it before the result came.
        let since = s.change_number(w());
        s.apply_chat_pinned(&pin(false));
        assert!(s.apply_own_pin(&pin(true), since).is_empty());
        assert!(!row(&s, 150).pinned);
        // Nothing seen since: the result applies.
        let since = s.change_number(w());
        let d = s.apply_own_pin(&pin(true), since);
        assert!(matches!(d[0], DeltaKind::MessageReplaced { .. }));
        assert_eq!(
            d[1],
            DeltaKind::PinsChanged {
                channel: ChannelId::new(CH).unwrap()
            }
        );
        assert_eq!(d.len(), 2);
        assert!(row(&s, 150).pinned);
    }

    #[test]
    fn a_pin_outside_the_loaded_rows_still_says_the_pins_changed() {
        let mut s = opened();
        let pinned = ChatPinned {
            message_id: mid(9_999),
            channel_id: ChannelId::new(CH).unwrap(),
            pinned: true,
        };
        assert_eq!(
            s.apply_chat_pinned(&pinned),
            [DeltaKind::PinsChanged {
                channel: ChannelId::new(CH).unwrap()
            }]
        );
        let elsewhere = ChatPinned {
            channel_id: ChannelId::new(CH + 1).unwrap(),
            ..pinned
        };
        assert_eq!(
            s.apply_chat_pinned(&elsewhere),
            [DeltaKind::PinsChanged {
                channel: ChannelId::new(CH + 1).unwrap()
            }],
            "no window for the channel"
        );
    }

    #[test]
    fn a_call_ends_through_an_edit_and_a_plain_edit_keeps_it() {
        let mut s = opened();
        let edit = |call| ChatEdited {
            message_id: mid(150),
            channel_id: ChannelId::new(CH).unwrap(),
            content: "call".into(),
            edited_at: None,
            attachments: None,
            mentions: Vec::new(),
            call,
            mention_roles: Vec::new(),
            mentions_everyone: false,
            mentions_here: false,
        };
        let time = |t: &str| Timestamp(t.to_owned());
        let ended = CallLog {
            started_at: time("2026-12-22T10:00:00Z"),
            ended_at: Some(time("2026-12-22T10:05:00Z")),
            participants: Vec::new(),
        };
        assert!(row(&s, 150).call.is_none());
        s.apply_chat_edited(&edit(Some(ended.clone())));
        assert_eq!(row(&s, 150).call.as_deref(), Some(&ended));
        assert_eq!(row(&s, 150).edited_at, None, "no edited mark");
        s.apply_chat_edited(&edit(None));
        assert_eq!(row(&s, 150).call.as_deref(), Some(&ended));
    }

    #[test]
    fn an_edit_or_delete_says_the_pins_changed_when_the_message_may_be_pinned() {
        let mut s = opened();
        let changed = DeltaKind::PinsChanged {
            channel: ChannelId::new(CH).unwrap(),
        };
        let edit = |id| ChatEdited {
            message_id: mid(id),
            channel_id: ChannelId::new(CH).unwrap(),
            content: "new".into(),
            edited_at: None,
            attachments: None,
            call: None,
            mentions: Vec::new(),
            mention_roles: Vec::new(),
            mentions_everyone: false,
            mentions_here: false,
        };
        let delete = |id| ChatDeleted {
            message_id: mid(id),
            channel_id: ChannelId::new(CH).unwrap(),
        };
        // A loaded row that is not pinned: the pins list cannot show it.
        assert!(!s.apply_chat_edited(&edit(150)).contains(&changed));
        assert!(!s.apply_chat_deleted(&delete(149)).contains(&changed));
        // A pinned one, and one not loaded.
        s.apply_chat_pinned(&ChatPinned {
            message_id: mid(150),
            channel_id: ChannelId::new(CH).unwrap(),
            pinned: true,
        });
        assert!(s.apply_chat_edited(&edit(150)).contains(&changed));
        assert!(s.apply_chat_edited(&edit(9_999)).contains(&changed));
        assert!(s.apply_chat_deleted(&delete(150)).contains(&changed));
        assert!(s.apply_chat_deleted(&delete(9_998)).contains(&changed));
        // Gone already: nothing to say again.
        assert!(s.apply_chat_deleted(&delete(150)).is_empty());
    }

    #[test]
    fn a_recheck_from_before_a_resync_is_read_again() {
        let mut s = opened();
        s.queue_recheck(w(), mid(150));
        let mut t = s.take_rechecks();
        assert_eq!(t.len(), 1);
        let ticket = t.remove(0);
        let f = s.begin_fetch(w()).unwrap();
        let p = page(
            (101..=200).rev().map(|i| wire(i, &[], false)).collect(),
            true,
        );
        s.finish_fetch(f, &[p], true, true, Rev(2));
        let stale = page(vec![wire(150, &[("👍", 9, false)], false)], true);
        let (d, next) = s.finish_recheck(ticket, Ok(&stale));
        assert!(d.is_empty());
        let next = next.expect("read again");
        assert_eq!(next.attempt(), 2);
        assert!(row(&s, 150).reactions.is_empty());
    }
}
