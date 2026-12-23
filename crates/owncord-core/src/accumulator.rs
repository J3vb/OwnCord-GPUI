//! The coalescing `DeltaAccumulator` (sections 3.2 and 4.4) and the
//! reference applier [`DeltaView`].
//!
//! The reducer pushes [`DeltaGroup`]s; the UI pump swaps everything out in
//! O(1) with [`DeltaAccumulator::take_all`]. A push never blocks and never
//! fails: merging keeps the pending set small, and a window with more than
//! [`WINDOW_OVERFLOW_ROWS`] pending rows is reported so the reducer can
//! replace them with a `WindowSnapshot` built from its own state.
//!
//! Merge table (per key, same session; everything else keeps order):
//!
//! | Earlier | Later (same key) | Result |
//! | --- | --- | --- |
//! | Appended/Prepended(row) | Replaced(row') | Appended/Prepended(row') |
//! | Appended/Prepended(row) | Removed | both dropped |
//! | Replaced | Replaced' | Replaced' |
//! | Replaced | Removed | Removed |
//! | any message delta for a window | WindowSnapshot (rev >= its rev) | snapshot only |
//! | HistoryChanged | HistoryChanged (same window) | last write wins |
//! | JumpTarget | JumpTarget (same window) | last write wins |
//! | any delta for a channel | ChannelRemoved | ChannelRemoved only |
//! | Member/Presence change for a user | MemberRemoved | MemberRemoved only |
//! | any member, presence or member snapshot delta | MembersSnapshot | MembersSnapshot only |
//! | Presence/Typing | Presence/Typing | last write wins |
//! | SlowModeStarted | SlowModeStarted (same channel) | last write wins |
//! | UnreadChanged | UnreadChanged (same channel) | last write wins |
//! | a whole-value kind (roles, timeouts, voice roster, policies, sidebar pins, categories, emoji, stickers, DM requests, their state) | the same kind | last write wins |
//! | DmsChanged | DmsChanged | last write wins |
//! | anything for a session | SessionEnded | SessionEnded only |
//!
//! `MessagesUnloaded` never merges; it is a barrier for later replaces and
//! removes of its keys.
//!
//! A `WindowSnapshot` moves a pending `JumpTarget` of its window behind
//! itself (a jump is answered after its rows), or drops it when the
//! snapshot no longer holds the message it found. It does not drop a
//! pending `HistoryChanged`: it carries
//! no edges of its own. That includes the overflow snapshot the session
//! builds for a window with too many pending rows, which does not re-send
//! edges, so the pending ones must survive it.
//!
//! Merging may empty an earlier group; empty groups are dropped. Groups are
//! never split or reordered, so a `ready` diff is never half-applied.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use owncord_proto::{ChannelId, SessionId};

use crate::delta::{Delta, DeltaGroup, DeltaKind, HistoryEdge, JumpLanding, WindowKey};
use crate::rows::{
    CategoryRow, ChannelRow, EmojiRow, MemberRow, MemberTimeout, MessageKey, MessageRow,
    PresenceRow, RoleRow, ServerPolicies, StickerRow, UnreadRow,
};

/// Pending rows for one window above which the reducer replaces them with
/// a snapshot (section 4.4).
pub const WINDOW_OVERFLOW_ROWS: usize = 2_000;

/// What a push reported.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PushOutcome {
    /// Windows whose pending rows passed [`WINDOW_OVERFLOW_ROWS`]: the
    /// reducer pushes a `WindowSnapshot` for each.
    pub overflowed: Vec<WindowKey>,
    /// The group was dropped because its session already ended.
    pub dropped: bool,
}

/// Receives delta groups from a session's reducer. Implementations never
/// block and never wait on the UI (section 3.3).
pub trait DeltaSink: Send + Sync + 'static {
    /// Queues one group.
    fn push(&self, group: DeltaGroup) -> PushOutcome;
}

/// A [`DeltaAccumulator`] shared between session reducers (producers) and
/// the UI pump (consumer). The mutex is held only for one push or one
/// swap, never across `.await` (section 3.3). After each push `wake` runs
/// outside the lock; it must not block.
pub struct SharedAccumulator {
    inner: std::sync::Mutex<DeltaAccumulator>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for SharedAccumulator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedAccumulator").finish_non_exhaustive()
    }
}

impl SharedAccumulator {
    /// An empty accumulator that calls `wake` after every push.
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            inner: std::sync::Mutex::new(DeltaAccumulator::new()),
            wake: Box::new(wake),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, DeltaAccumulator> {
        // A panic while the lock was held leaves whole groups only: a push
        // or a swap either happened or did not.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Takes every pending group (O(1) swap).
    pub fn take_all(&self) -> VecDeque<DeltaGroup> {
        self.lock().take_all()
    }

    /// Groups waiting.
    pub fn group_count(&self) -> usize {
        self.lock().group_count()
    }

    /// See [`DeltaAccumulator::close_gate`]. Linearizable with pushes: a
    /// push that returns after this call returned was dropped.
    pub fn close_gate(&self, session: SessionId) {
        self.lock().close_gate(session);
    }

    /// Groups removed by merging so far.
    pub fn merged_count(&self) -> u64 {
        self.lock().merged_count()
    }
}

impl DeltaSink for SharedAccumulator {
    fn push(&self, group: DeltaGroup) -> PushOutcome {
        let outcome = self.lock().push(group);
        (self.wake)();
        outcome
    }
}

/// The coalescing accumulator. Not synchronised: the client wraps it in a
/// mutex held only for a push or a swap, never across `.await`.
#[derive(Debug, Default)]
pub struct DeltaAccumulator {
    groups: VecDeque<DeltaGroup>,
    pending_rows: HashMap<(SessionId, WindowKey), usize>,
    ended: HashSet<SessionId>,
    gated: HashSet<SessionId>,
    merged: u64,
}

impl DeltaAccumulator {
    /// An empty accumulator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pending groups.
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Whether nothing is pending.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Deltas removed by merging so far (a counter for diagnostics).
    pub fn merged_count(&self) -> u64 {
        self.merged
    }

    /// Takes every pending group, oldest first (an O(1) swap).
    pub fn take_all(&mut self) -> VecDeque<DeltaGroup> {
        self.pending_rows.clear();
        std::mem::take(&mut self.groups)
    }

    /// Closes the routing gate of `session` (teardown step 1): from now on
    /// only its `SessionEnded` barrier is accepted. Pending groups stay;
    /// the barrier removes them.
    pub fn close_gate(&mut self, session: SessionId) {
        self.gated.insert(session);
    }

    /// Queues `group`, merging it with pending deltas of the same session.
    /// A group for a session that already pushed `SessionEnded`, or whose
    /// gate is closed (unless it is the barrier), is dropped.
    pub fn push(&mut self, group: DeltaGroup) -> PushOutcome {
        let session = group.session_id;
        let barrier = !group.deltas.is_empty()
            && group
                .deltas
                .iter()
                .all(|d| matches!(d.kind, DeltaKind::SessionEnded));
        if self.ended.contains(&session) || (self.gated.contains(&session) && !barrier) {
            return PushOutcome {
                dropped: true,
                ..PushOutcome::default()
            };
        }
        let mut outcome = PushOutcome::default();
        self.groups.push_back(DeltaGroup {
            session_id: session,
            rev: group.rev,
            deltas: Vec::with_capacity(group.deltas.len()),
        });
        for delta in group.deltas {
            if let Some(w) = self.add(delta)
                && !outcome.overflowed.contains(&w)
            {
                outcome.overflowed.push(w);
            }
        }
        let before = self.groups.len();
        // The new (last) group may also be empty if every delta merged away.
        self.groups.retain(|g| !g.deltas.is_empty());
        let removed = before.saturating_sub(self.groups.len());
        self.merged = self
            .merged
            .saturating_add(u64::try_from(removed).unwrap_or(0));
        outcome
    }

    /// Adds one delta to the last group after applying the merge table.
    /// Returns the window when it passed the overflow mark.
    fn add(&mut self, delta: Delta) -> Option<WindowKey> {
        let s = delta.session_id;
        let mut keep = true;
        let mut requeue = None;
        match &delta.kind {
            DeltaKind::SessionEnded => {
                self.remove_where(|d| d.session_id == s);
                self.pending_rows.retain(|(sid, _), _| *sid != s);
                self.ended.insert(s);
            }
            DeltaKind::WindowSnapshot {
                window, rev, rows, ..
            } => {
                let (w, r) = (*window, *rev);
                let jump = self.take_jump(s, w);
                self.remove_where(|d| {
                    d.session_id == s
                        && d.kind.window() == Some(w)
                        && d.rev <= r
                        && !matches!(d.kind, DeltaKind::HistoryChanged { .. })
                });
                self.pending_rows.remove(&(s, w));
                // A jump is answered after its rows: it moves behind the
                // snapshot, and goes when the snapshot no longer holds a
                // message it found.
                requeue = jump.filter(|j| match j.kind {
                    DeltaKind::JumpTarget {
                        message,
                        landing: JumpLanding::Found,
                        ..
                    } => rows.iter().any(|row| row.server_id() == Some(message)),
                    _ => true,
                });
            }
            DeltaKind::ChannelRemoved { channel } => {
                let c = *channel;
                self.remove_where(|d| d.session_id == s && d.kind.channel() == Some(c));
                self.pending_rows
                    .retain(|(sid, w), _| !(*sid == s && w.0 == c));
            }
            DeltaKind::MemberRemoved { user } => {
                let u = *user;
                self.remove_where(|d| d.session_id == s && d.kind.user() == Some(u));
            }
            DeltaKind::MembersSnapshot { .. } => {
                self.remove_where(|d| d.session_id == s && d.kind.is_member_list());
            }
            k if k.is_whole_value() => {
                let d = std::mem::discriminant(k);
                self.remove_where(|x| x.session_id == s && std::mem::discriminant(&x.kind) == d);
            }
            DeltaKind::DmsChanged { .. } => {
                self.remove_where(|d| {
                    d.session_id == s && matches!(d.kind, DeltaKind::DmsChanged { .. })
                });
            }
            DeltaKind::UnreadChanged { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::UnreadChanged { channel, .. } if *channel == c)
                });
            }
            DeltaKind::PresenceChanged { user, .. } => {
                let u = *user;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::PresenceChanged { user, .. } if *user == u)
                });
            }
            DeltaKind::TypingChanged { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::TypingChanged { channel, .. } if *channel == c)
                });
            }
            DeltaKind::SlowModeStarted { channel, .. } => {
                let c = *channel;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::SlowModeStarted { channel, .. } if *channel == c)
                });
            }
            DeltaKind::HistoryChanged { window, .. } => {
                let w = *window;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::HistoryChanged { window, .. } if *window == w)
                });
            }
            DeltaKind::JumpTarget { window, .. } => {
                let w = *window;
                self.remove_where(|d| {
                    d.session_id == s
                        && matches!(&d.kind, DeltaKind::JumpTarget { window, .. } if *window == w)
                });
            }
            DeltaKind::MessageReplaced { window, row } => {
                keep = !self.merge_replaced(s, *window, row);
            }
            DeltaKind::MessageRemoved { window, key } => {
                keep = !self.merge_removed(s, *window, *key);
            }
            _ => {}
        }
        let mut overflow = None;
        if let DeltaKind::MessagesAppended { window, rows }
        | DeltaKind::MessagesPrepended { window, rows } = &delta.kind
        {
            let count = self.pending_rows.entry((s, *window)).or_insert(0);
            *count = count.saturating_add(rows.len());
            if *count > WINDOW_OVERFLOW_ROWS {
                overflow = Some(*window);
            }
        }
        if keep {
            if let Some(last) = self.groups.back_mut() {
                last.deltas.push(delta);
                last.deltas.extend(requeue);
            }
        } else {
            self.merged = self.merged.saturating_add(1);
        }
        overflow
    }

    /// Takes the pending jump answer of window `w`, if any.
    fn take_jump(&mut self, s: SessionId, w: WindowKey) -> Option<Delta> {
        let is_jump = |d: &Delta| {
            d.session_id == s
                && matches!(&d.kind, DeltaKind::JumpTarget { window, .. } if *window == w)
        };
        for g in self.groups.iter_mut().rev() {
            if let Some(ix) = g.deltas.iter().position(is_jump) {
                return Some(g.deltas.remove(ix));
            }
        }
        None
    }

    fn remove_where(&mut self, mut pred: impl FnMut(&Delta) -> bool) {
        for g in &mut self.groups {
            let before = g.deltas.len();
            g.deltas.retain(|d| !pred(d));
            let removed = before.saturating_sub(g.deltas.len());
            self.merged = self
                .merged
                .saturating_add(u64::try_from(removed).unwrap_or(0));
        }
    }

    /// Finds the latest pending delta that touches `key` in `window`.
    /// Returns (group index, delta index) or `None` when a barrier (a
    /// snapshot of the window, or an echo reconciliation of that key) comes
    /// first or nothing touches it.
    fn latest_touching(
        &self,
        s: SessionId,
        window: WindowKey,
        key: MessageKey,
    ) -> Option<(usize, usize)> {
        for (gi, g) in self.groups.iter().enumerate().rev() {
            for (di, d) in g.deltas.iter().enumerate().rev() {
                if d.session_id != s || d.kind.window() != Some(window) {
                    continue;
                }
                match &d.kind {
                    DeltaKind::MessagesAppended { rows, .. }
                    | DeltaKind::MessagesPrepended { rows, .. } => {
                        if rows.iter().any(|r| r.key == key) {
                            return Some((gi, di));
                        }
                    }
                    DeltaKind::MessageReplaced { row, .. } => {
                        if row.key == key {
                            return Some((gi, di));
                        }
                    }
                    DeltaKind::MessageRemoved { key: k, .. } => {
                        if *k == key {
                            return None;
                        }
                    }
                    DeltaKind::EchoReconciled { local, row, .. } => {
                        // Where the confirmed row goes depends on the rows
                        // with lower ids being there (G-775).
                        let placed_by = matches!(
                            (key, row.server_id()),
                            (MessageKey::Server(k), Some(id)) if k < id
                        );
                        if placed_by || row.key == key || MessageKey::Local(*local) == key {
                            return None;
                        }
                    }
                    DeltaKind::MessagesUnloaded { keys, .. } => {
                        if keys.contains(&key) {
                            return None;
                        }
                    }
                    DeltaKind::WindowSnapshot { .. } => return None,
                    _ => {}
                }
            }
        }
        None
    }

    /// Returns `true` when `row` was merged into an earlier delta.
    fn merge_replaced(&mut self, s: SessionId, window: WindowKey, row: &Arc<MessageRow>) -> bool {
        let Some((gi, di)) = self.latest_touching(s, window, row.key) else {
            return false;
        };
        let Some(d) = self.groups.get_mut(gi).and_then(|g| g.deltas.get_mut(di)) else {
            return false;
        };
        match &mut d.kind {
            DeltaKind::MessagesAppended { rows, .. }
            | DeltaKind::MessagesPrepended { rows, .. } => {
                if let Some(slot) = rows.iter_mut().find(|r| r.key == row.key) {
                    *slot = Arc::clone(row);
                }
                true
            }
            DeltaKind::MessageReplaced { .. } => {
                if let Some(g) = self.groups.get_mut(gi) {
                    g.deltas.remove(di);
                    self.merged = self.merged.saturating_add(1);
                }
                false
            }
            _ => false,
        }
    }

    /// Returns `true` when the removal cancelled an earlier append.
    fn merge_removed(&mut self, s: SessionId, window: WindowKey, key: MessageKey) -> bool {
        loop {
            let Some((gi, di)) = self.latest_touching(s, window, key) else {
                return false;
            };
            let Some(g) = self.groups.get_mut(gi) else {
                return false;
            };
            let Some(d) = g.deltas.get_mut(di) else {
                return false;
            };
            match &mut d.kind {
                DeltaKind::MessagesAppended { rows, .. }
                | DeltaKind::MessagesPrepended { rows, .. } => {
                    rows.retain(|r| r.key != key);
                    if rows.is_empty() {
                        g.deltas.remove(di);
                    }
                    self.merged = self.merged.saturating_add(1);
                    return true;
                }
                DeltaKind::MessageReplaced { .. } => {
                    g.deltas.remove(di);
                    self.merged = self.merged.saturating_add(1);
                    // An append before the replace may still be pending.
                }
                _ => return false,
            }
        }
    }
}

/// The reference applier: how a view model applies deltas. View models in
/// `owncord-viewmodel` must give the same result; tests use this to check
/// what the UI would show (merged against unmerged, edge case 1).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DeltaView {
    /// Rows per window, in display order.
    pub windows: BTreeMap<WindowKey, Vec<Arc<MessageRow>>>,
    /// Stale flags per window.
    pub stale: BTreeMap<WindowKey, bool>,
    /// History edges per window: (older, newer).
    pub history: BTreeMap<WindowKey, (HistoryEdge, HistoryEdge)>,
    /// The last jump answered per window.
    pub jumps: BTreeMap<WindowKey, (owncord_proto::MessageId, JumpLanding)>,
    /// The channel tree.
    pub channels: Vec<Arc<ChannelRow>>,
    /// Members.
    pub members: BTreeMap<owncord_proto::UserId, Arc<MemberRow>>,
    /// Presence per user.
    pub presence: BTreeMap<owncord_proto::UserId, Arc<PresenceRow>>,
    /// The role list.
    pub roles: Vec<Arc<RoleRow>>,
    /// The timeout list.
    pub timeouts: Vec<MemberTimeout>,
    /// Unread counters per channel.
    pub unread: BTreeMap<ChannelId, UnreadRow>,
    /// Typing per channel.
    pub typing: BTreeMap<ChannelId, Arc<[owncord_proto::UserId]>>,
    /// Since when slow mode holds the viewer back.
    pub slow: BTreeMap<ChannelId, std::time::Instant>,
    /// The voice roster.
    pub voice: Vec<owncord_proto::payloads::VoiceStateRow>,
    /// The DM call state.
    pub calls: Arc<crate::calls::CallsView>,
    /// The voice channel sessions.
    pub voice_rooms: Vec<crate::voice_rooms::VoiceRoom>,
    /// The open DMs, most recent first.
    pub dms: Vec<Arc<crate::rows::DmRow>>,
    /// The waiting DM message requests, newest first.
    pub dm_requests: Vec<Arc<crate::dm_requests::RequestRow>>,
    /// The users the viewer has blocked, by id.
    pub blocks: Vec<owncord_proto::UserId>,
    /// Where that list stands.
    pub dm_inbox: crate::dm_requests::InboxState,
    /// How often the moderation queues changed.
    pub moderation: crate::moderation::QueueChanges,
    /// The server's policies.
    pub policies: Option<Arc<ServerPolicies>>,
    /// Sidebar pins.
    pub sidebar_pins: Vec<ChannelId>,
    /// The category list.
    pub categories: Vec<Arc<CategoryRow>>,
    /// Custom emoji.
    pub emoji: Vec<Arc<EmojiRow>>,
    /// Custom stickers.
    pub stickers: Vec<Arc<StickerRow>>,
    /// Known threads.
    pub threads: Vec<Arc<crate::threads::ThreadRow>>,
    /// Ended sessions.
    pub ended: Vec<SessionId>,
}

impl DeltaView {
    /// Applies every group in order.
    pub fn apply_all<'a>(&mut self, groups: impl IntoIterator<Item = &'a DeltaGroup>) {
        for g in groups {
            self.apply_group(g);
        }
    }

    /// Applies one group.
    pub fn apply_group(&mut self, group: &DeltaGroup) {
        for d in &group.deltas {
            self.apply(&d.kind, d.session_id);
        }
    }

    /// Applies one delta.
    pub fn apply(&mut self, kind: &DeltaKind, session: SessionId) {
        match kind {
            DeltaKind::MessagesAppended { window, rows } => {
                let list = self.windows.entry(*window).or_default();
                for r in rows {
                    if !list.iter().any(|x| x.key == r.key) {
                        list.push(Arc::clone(r));
                    }
                }
            }
            DeltaKind::MessagesPrepended { window, rows } => {
                let list = self.windows.entry(*window).or_default();
                list.splice(0..0, rows.iter().cloned());
            }
            DeltaKind::MessagesUnloaded { window, keys } => {
                if let Some(l) = self.windows.get_mut(window) {
                    l.retain(|x| !keys.contains(&x.key));
                }
            }
            DeltaKind::HistoryChanged {
                window,
                older,
                newer,
            } => {
                self.history.insert(*window, (*older, *newer));
            }
            DeltaKind::JumpTarget {
                window,
                message,
                landing,
            } => {
                self.jumps.insert(*window, (*message, *landing));
            }
            DeltaKind::MessageReplaced { window, row } => {
                if let Some(slot) = self
                    .windows
                    .get_mut(window)
                    .and_then(|l| l.iter_mut().find(|x| x.key == row.key))
                {
                    *slot = Arc::clone(row);
                }
            }
            DeltaKind::MessageRemoved { window, key } => {
                if let Some(l) = self.windows.get_mut(window) {
                    l.retain(|x| x.key != *key);
                }
            }
            DeltaKind::EchoReconciled { window, local, row } => {
                let list = self.windows.entry(*window).or_default();
                let local_key = MessageKey::Local(*local);
                let already = list.iter().any(|x| x.key == row.key);
                if already {
                    list.retain(|x| x.key != local_key);
                    if let Some(slot) = list.iter_mut().find(|x| x.key == row.key) {
                        *slot = Arc::clone(row);
                    }
                } else if let Some(echo) = list.iter().position(|x| x.key == local_key) {
                    let id = row.server_id();
                    let after = list
                        .iter()
                        .rposition(|x| x.server_id().is_some_and(|x| Some(x) < id))
                        .filter(|at| *at > echo);
                    match after {
                        Some(at) => {
                            list.remove(echo);
                            list.insert(at, Arc::clone(row));
                        }
                        None => {
                            if let Some(slot) = list.get_mut(echo) {
                                *slot = Arc::clone(row);
                            }
                        }
                    }
                } else {
                    list.push(Arc::clone(row));
                }
            }
            DeltaKind::WindowSnapshot {
                window,
                rows,
                stale,
                ..
            } => {
                self.windows.insert(*window, rows.to_vec());
                self.stale.insert(*window, *stale);
            }
            DeltaKind::WindowFreshness { window, stale } => {
                self.stale.insert(*window, *stale);
            }
            DeltaKind::ChannelTreeChanged { channels } => {
                self.channels = channels.to_vec();
            }
            DeltaKind::ChannelRemoved { channel } => {
                self.channels.retain(|c| c.id != *channel);
                self.windows.retain(|w, _| w.0 != *channel);
                self.stale.retain(|w, _| w.0 != *channel);
                self.history.retain(|w, _| w.0 != *channel);
                self.typing.remove(channel);
                self.slow.remove(channel);
                self.unread.remove(channel);
            }
            DeltaKind::MembersSnapshot { members } => {
                self.members = members.iter().map(|(m, _)| (m.id, Arc::clone(m))).collect();
                self.presence = members.iter().map(|(m, p)| (m.id, Arc::clone(p))).collect();
            }
            DeltaKind::MemberChanged { row } => {
                self.members.insert(row.id, Arc::clone(row));
            }
            DeltaKind::MemberRemoved { user } => {
                self.members.remove(user);
                self.presence.remove(user);
            }
            DeltaKind::PresenceChanged { user, presence } => {
                self.presence.insert(*user, Arc::clone(presence));
            }
            DeltaKind::RolesChanged { roles } => {
                self.roles = roles.to_vec();
            }
            DeltaKind::TimeoutsChanged { timeouts } => {
                self.timeouts = timeouts.to_vec();
            }
            DeltaKind::UnreadChanged { channel, unread } => {
                self.unread.insert(*channel, *unread);
            }
            DeltaKind::TypingChanged { channel, users } => {
                self.typing.insert(*channel, Arc::clone(users));
            }
            DeltaKind::SlowModeStarted { channel, at } => {
                self.slow.insert(*channel, *at);
            }
            DeltaKind::VoiceRosterChanged { roster, .. } => {
                self.voice = roster.to_vec();
            }
            DeltaKind::CallsChanged { calls } => {
                self.calls = Arc::clone(calls);
            }
            DeltaKind::VoiceRoomsChanged { rooms } => {
                self.voice_rooms = rooms.to_vec();
            }
            DeltaKind::DmsChanged { dms } => {
                self.dms = dms.to_vec();
            }
            DeltaKind::DmRequestsChanged { requests } => {
                self.dm_requests = requests.to_vec();
            }
            DeltaKind::BlocksChanged { users } => {
                self.blocks = users.to_vec();
            }
            DeltaKind::DmInboxChanged { state } => {
                self.dm_inbox = *state;
            }
            DeltaKind::ModerationQueuesChanged { changes } => {
                self.moderation = *changes;
            }
            DeltaKind::PoliciesChanged { policies } => {
                self.policies = Some(Arc::clone(policies));
            }
            // A signal to read a channel's pins again; no state of its own.
            DeltaKind::PinsChanged { .. } => {}
            DeltaKind::SidebarPinsChanged { channels } => {
                self.sidebar_pins = channels.to_vec();
            }
            DeltaKind::CategoriesChanged { categories } => {
                self.categories = categories.to_vec();
            }
            DeltaKind::EmojiChanged { emoji } => {
                self.emoji = emoji.to_vec();
            }
            DeltaKind::StickersChanged { stickers } => {
                self.stickers = stickers.to_vec();
            }
            DeltaKind::ThreadsChanged { threads } => {
                self.threads = threads.to_vec();
            }
            DeltaKind::SessionEnded => {
                // Step 1 views hold one session; ending it clears them.
                let ended = self.ended.clone();
                *self = Self::default();
                self.ended = ended;
                self.ended.push(session);
            }
        }
    }

    /// The server ids of a window's delivered rows, in display order.
    pub fn server_ids(&self, window: WindowKey) -> Vec<i64> {
        self.windows
            .get(&window)
            .map(|l| {
                l.iter()
                    .filter_map(|r| r.server_id().map(owncord_proto::MessageId::get))
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests;
