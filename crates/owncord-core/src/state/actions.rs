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
    /// Reads of this row so far, this one included.
    attempt: u8,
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
    pub(super) fn note_rechecks(&mut self, from: u64, ids: impl Iterator<Item = MessageId>) {
        for id in ids {
            if self.rechecks.len() >= MAX_RECHECKS {
                break;
            }
            if self.other_since(from, id) {
                self.rechecks.insert(id);
            }
        }
    }

    /// Applies `f` to the row `id`, loaded or held; the replaced loaded row
    /// when it changed.
    fn change_row(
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

fn replaced(window: WindowKey, row: Option<Arc<MessageRow>>) -> Vec<DeltaKind> {
    row.map(|row| DeltaKind::MessageReplaced { window, row })
        .into_iter()
        .collect()
}

impl DomainState {
    /// `reaction_update`. The viewer's own change applies once whether it
    /// is the echo of an optimistic change or comes from another device.
    pub fn apply_reaction_update(&mut self, r: &ReactionUpdate) -> Vec<DeltaKind> {
        let mine = self.me.as_ref().is_some_and(|me| me.id == r.user_id);
        self.react(
            WindowKey(r.channel_id),
            r.message_id,
            &r.emoji,
            r.action,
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

    /// `chat_pinned`, or a pin the viewer's own REST call made.
    pub fn apply_chat_pinned(&mut self, p: &ChatPinned) -> Vec<DeltaKind> {
        let w = WindowKey(p.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        win.remember_mark(p.message_id, Mark::Pin(p.pinned));
        let row = win.change_row(p.message_id, |row| {
            let changed = row.pinned != p.pinned;
            row.pinned = p.pinned;
            changed
        });
        replaced(w, row)
    }

    /// `chat_bulk_deleted`: each id as a `chat_deleted`.
    pub fn apply_chat_bulk_deleted(&mut self, b: &ChatBulkDeleted) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for id in &b.ids {
            out.extend(self.apply_chat_deleted(&ChatDeleted {
                message_id: *id,
                channel_id: b.channel_id,
            }));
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
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return (Vec::new(), None);
        };
        let again = |win: &Window| RecheckTicket {
            from: win.edit_seq,
            attempt: ticket.attempt.saturating_add(1),
            ..ticket
        };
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
        let fresh = win.with_marks_since(ticket.from, MessageRow::from_wire(m));
        let row = win.change_row(ticket.message, |row| {
            row.reactions = Arc::clone(&fresh.reactions);
            row.pinned = fresh.pinned;
            true
        });
        (replaced(ticket.window, row), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delta::Rev;
    use crate::rows::Reaction;
    use crate::state::{Me, PageDir};
    use owncord_proto::payloads::ChatMessage;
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
            messages: msgs,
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
            action,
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
        assert_eq!(d.len(), 2);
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
}
