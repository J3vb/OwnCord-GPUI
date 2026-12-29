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
use crate::history::PAGE_LIMIT;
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

    /// Whether its rows can be read again as a whole. One that shows history
    /// around a jump is left out, such a read would move it.
    fn can_reread(&self) -> bool {
        !self.detached() && self.anchor.is_none()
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

    /// The windows with more than `rows` rows to read again, those that are
    /// `running` counted, and more than their pages: each is to be read as a
    /// whole instead.
    pub fn take_many_rechecks(
        &mut self,
        rows: usize,
        running: impl Fn(WindowKey) -> usize,
    ) -> Vec<WindowKey> {
        let mut out = Vec::new();
        for (w, win) in &mut self.windows {
            let pages = win.rows.len().div_ceil(PAGE_LIMIT as usize);
            let few = win.rechecks.len() + running(*w) <= rows.max(pages);
            if few || win.rechecks.is_empty() || win.fetching || !win.can_reread() {
                continue;
            }
            win.rechecks.clear();
            win.unseen_changes = true;
            out.push(*w);
        }
        out
    }

    /// The rows to read again, as started reads. Those of a window whose
    /// revalidation runs wait until it landed, except around a jump.
    pub fn take_rechecks(&mut self) -> Vec<RecheckTicket> {
        let mut out = Vec::new();
        for (w, win) in &mut self.windows {
            if win.fetching && win.can_reread() {
                continue;
            }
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
            // The window was read meanwhile, which may not have reached this
            // row: however often that happens, it is still to be read.
            return (Vec::new(), Some(again(win)));
        }
        let Ok(page) = page else {
            let next = (ticket.attempt < MAX_RECHECK_ATTEMPTS).then(|| again(win));
            // Given up, for one while the connection is away: the next one
            // reads the window again.
            win.unseen_changes |= next.is_none();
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
