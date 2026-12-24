//! Authoritative domain state on the tokio side and its reducers for
//! channels and messages (sections 4.1 to 4.3, 5.5).
//!
//! Only the session task owns a [`DomainState`]; every mutation goes
//! through the reducer functions here, which return the deltas the change
//! produced. Nothing here does I/O or awaits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use owncord_proto::payloads::{
    Capabilities, ChannelKind, ChatDeleted, ChatEdited, ChatMessage, ChatSendOk, DmRequest,
    DmRequestList, DmSummary, MessageLinkPreviews, MessagePage, PollUpdate, ReadyChannel,
    VoiceE2eeAnnounceIn, VoiceStateRow, VoiceWatching,
};
use owncord_proto::{
    ChannelId, ClientMessageId, DmRequestId, MessageId, RequestId, UserId, WsErrorCode,
};

use owncord_text::is_blank;
use tokio::time::Instant;

use crate::blocks::{BlockRead, BlockState};
use crate::delta::{DeltaKind, HistoryEdge, Rev, RosterCounts, WindowKey};
use crate::dm_requests::{InboxState, RequestRead, RequestRow, RequestState};
use crate::dms::DmState;
use crate::members::{Members, ReadyMembers};
use crate::outbox::{Ack, Outbox};
use crate::read_state::{ReadPanes, ReadTracker};
use crate::rows::{
    Byline, CardOffer, ChannelRow, DmRow, MAX_ROW_ATTACHMENTS, MAX_ROW_MENTIONS, Mentions,
    MessageKey, MessageRow, ReplyRef, RowState, UnreadRow, capped, clean_name,
};
use crate::server_state::ServerState;
use crate::typing::TypingState;

mod actions;
mod polls;
mod thread_state;
pub use actions::RecheckTicket;

/// Rows kept per open window (section 8: 500 per open conversation).
pub const RESIDENT_ROWS: usize = 500;
/// Rows kept per open window once older history was loaded (section 8:
/// 2,000 while scrolling history).
pub const HISTORY_ROWS: usize = 2_000;
/// Live rows held for a window detached from the live tail, merged when it
/// reattaches; past this the oldest go and a revalidation closes the gap.
pub const HELD_LIVE_ROWS: usize = 500;
/// Deleted ids remembered per window so a history page never brings a
/// deleted message back.
const RECENT_DELETES: usize = 1_024;
/// Edits remembered per window for pages and revalidations in flight.
const RECENT_EDITS: usize = 256;
/// The most screens the server lets one person watch.
const MAX_WATCHED: usize = 16;
/// Rows kept per cached window that is not visible (section 8).
pub const CACHED_ROWS: usize = 100;
/// Non-visible windows kept in the recent cache (section 8).
pub const CACHED_WINDOWS: usize = 8;
/// Deletes remembered while a revalidation fetch is in flight.
const MAX_DELETES_DURING_FETCH: usize = 1_024;
/// Activity hints kept until the window can judge them.
const MAX_HINTS: usize = 16;

/// How far a window's rows are known to have no hole.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Coverage {
    /// Up to the newest row: nothing was missed since the last read.
    Whole,
    /// Nothing is known: no read of the window has landed.
    #[default]
    Never,
    /// Up to this message; rows above it arrived live around a gap.
    Through(MessageId),
}

/// One message window.
#[derive(Debug, Default)]
pub struct Window {
    rows: BTreeMap<MessageId, Arc<MessageRow>>,
    stale: bool,
    dm: bool,
    /// Bumped per revalidation; a fetch result for an older generation is
    /// dropped.
    fetch_gen: u64,
    fetching: bool,
    /// No revalidation has completed since the window opened: it is fetched
    /// after the next `auth_ok` even when it is a DM.
    needs_fetch: bool,
    /// Messages deleted while a fetch was in flight: the fetched page may
    /// still list them, and they must not come back.
    deleted_during_fetch: VecDeque<MessageId>,
    /// Visibility order for the recent-window cache.
    last_visible: u64,
    /// Older pages were loaded: the cap is [`HISTORY_ROWS`].
    history: bool,
    /// Edge above the first row.
    older: HistoryEdge,
    /// Edge below the last row; anything but `End` means detached from the
    /// live tail.
    newer: HistoryEdge,
    /// The generation of the page this window accepts: set by each page
    /// start and moved on by each revalidation, from a counter shared by
    /// all windows, so a page outliving its window never matches a later
    /// window of the same channel.
    page_gen: u64,
    /// Live rows that arrived while detached, by id.
    held_live: BTreeMap<MessageId, Arc<MessageRow>>,
    /// The newest held row dropped past [`HELD_LIVE_ROWS`], if any.
    held_dropped: Option<MessageId>,
    /// Recently deleted ids.
    recent_deletes: VecDeque<MessageId>,
    /// Recent edits and link card frames, numbered: a page or revalidation
    /// read before one arrived would bring the old state back, so those
    /// that arrived while it ran are applied to what it brings.
    recent_edits: VecDeque<(u64, RecentChange)>,
    /// Recent pin and reaction changes, numbered with the edits (see
    /// `actions`).
    recent_marks: VecDeque<(u64, MessageId, actions::Mark)>,
    /// Rows a page brought while another user's reaction to them arrived:
    /// read again (`actions`).
    rechecks: std::collections::BTreeSet<MessageId>,
    /// The number of the next edit or mark.
    edit_seq: u64,
    /// `edit_seq` when the running page started.
    page_edits_from: u64,
    /// `edit_seq` when the running revalidation started.
    fetch_edits_from: u64,
    /// Where the last page of each end stopped, when that is past the rows
    /// (every row it brought was deleted meanwhile): the next page starts
    /// there, so a page of deleted rows is not read again forever.
    cursor_older: Option<MessageId>,
    cursor_newer: Option<MessageId>,
    /// The message the reader jumped to while the window shows history
    /// around it: a revalidation reads around it again instead of the
    /// newest page, so a reconnect keeps the reader's place. Cleared when
    /// the window reaches the live tail.
    anchor: Option<MessageId>,
    /// A jump the view has not been answered for yet.
    jump_owed: bool,
    coverage: Coverage,
    /// The window was whole when the connection dropped.
    whole_at_drop: bool,
    /// Edits and deletes may have been missed: the next revalidation reads
    /// back to the oldest held row, and rows it does not reach are dropped.
    unseen_changes: bool,
    /// Messages activity hints named for this window, not judged yet.
    hinted: BTreeSet<MessageId>,
}

/// Which end of a window a history page extends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageDir {
    /// Older history, above the first row (`before`).
    Older,
    /// Newer history, below the last row (`after`), while detached.
    Newer,
}

/// A started history page read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageTicket {
    /// The window.
    pub window: WindowKey,
    /// Its page generation when the read started.
    pub generation: u64,
    /// Which end.
    pub dir: PageDir,
    /// The page starts past this id.
    pub from: MessageId,
    /// The threads' live-change count when the read started.
    pub threads_from: u64,
    /// The newest message the unread counter had heard of at the start.
    pub heard: Option<MessageId>,
}

/// The DM close and `dm_channel_open` counts at one moment
/// ([`DomainState::dm_marks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmMarks {
    /// DM closes so far.
    pub closes: u64,
    /// `dm_channel_open` frames so far.
    pub opens: u64,
}

/// What [`DomainState::finish_page`] asks of the session.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PageOutcome {
    /// The deltas.
    pub deltas: Vec<DeltaKind>,
    /// The window reattached but live rows were lost while detached: start a
    /// revalidation.
    pub revalidate: bool,
}

impl Window {
    fn cap(&self) -> usize {
        if self.history {
            HISTORY_ROWS
        } else {
            RESIDENT_ROWS
        }
    }

    fn detached(&self) -> bool {
        self.newer != HistoryEdge::End
    }

    fn edges(&self, w: WindowKey) -> DeltaKind {
        DeltaKind::HistoryChanged {
            window: w,
            older: self.older,
            newer: self.newer,
        }
    }

    /// Unloads the oldest rows past the cap; the older edge becomes `More`.
    /// Nothing while an older page is in flight: the window runs over the
    /// cap until it lands (it trims from the newest end then), so live rows
    /// never cancel the page.
    fn evict_oldest(&mut self) -> Vec<MessageKey> {
        let mut gone = Vec::new();
        if self.older == HistoryEdge::Loading {
            return gone;
        }
        while self.rows.len() > self.cap() {
            if let Some((id, _)) = self.rows.pop_first() {
                gone.push(MessageKey::Server(id));
            }
        }
        if !gone.is_empty() {
            self.older = HistoryEdge::More;
            self.cursor_older = None;
        }
        gone
    }

    fn remember_delete(&mut self, id: MessageId) {
        if self.recent_deletes.len() >= RECENT_DELETES {
            self.recent_deletes.pop_front();
        }
        self.recent_deletes.push_back(id);
    }

    fn remember(&mut self, change: RecentChange) {
        if self.recent_edits.len() >= RECENT_EDITS {
            self.recent_edits.pop_front();
        }
        self.recent_edits.push_back((self.edit_seq, change));
        self.edit_seq = self.edit_seq.wrapping_add(1);
    }

    /// The row as the edits numbered `from` or later leave it.
    fn with_edits_since(&self, from: u64, row: MessageRow) -> MessageRow {
        let Some(id) = row.server_id() else {
            return row;
        };
        let mut row = row;
        let parent = row.reply.as_ref().map(|r| r.id);
        for (_, c) in self.recent_edits.iter().filter(|(n, _)| *n >= from) {
            if c.message_id() == id {
                c.apply(&mut row);
            } else if Some(c.message_id()) == parent
                && let RecentChange::Edit(e) = c
            {
                row.refresh_reply(e.message_id, &e.content);
            }
        }
        // A parent deleted while the page was read: its snippet is gone.
        if let Some(parent) = row.reply.as_ref().map(|r| r.id)
            && self.recent_deletes.contains(&parent)
        {
            row.redact_reply(parent);
        }
        self.keep_newer_poll(id, &mut row);
        self.with_marks_since(from, row)
    }
}

/// An edit or a link card frame, kept to re-apply to a page read that
/// started before it arrived.
#[derive(Debug)]
enum RecentChange {
    Edit(Arc<ChatEdited>),
    Cards(Arc<MessageLinkPreviews>),
    /// The flag: the viewer is the voter.
    Poll(Arc<PollUpdate>, bool),
}

impl RecentChange {
    fn message_id(&self) -> MessageId {
        match self {
            Self::Edit(e) => e.message_id,
            Self::Cards(c) => c.message_id,
            Self::Poll(u, _) => u.message_id,
        }
    }

    fn apply(&self, row: &mut MessageRow) {
        match self {
            Self::Edit(e) => edit_row(row, e),
            Self::Cards(c) => {
                row.link_cards.offer(&c.content_version, &c.link_previews);
            }
            Self::Poll(u, mine) => {
                polls::update_row(row, u, *mine);
            }
        }
    }
}

/// Applies `chat_edited` to a row.
fn edit_row(row: &mut MessageRow, e: &ChatEdited) {
    row.set_content(&e.content);
    row.mentions = Mentions {
        everyone: e.mentions_everyone,
        here: e.mentions_here,
        users: capped(&e.mentions, MAX_ROW_MENTIONS),
        roles: capped(&e.mention_roles, MAX_ROW_MENTIONS),
    };
    row.edited_at = e.edited_at.as_ref().map(|t| Arc::from(t.0.as_str()));
    if let Some(list) = &e.attachments {
        row.attachments = capped(list, MAX_ROW_ATTACHMENTS);
    }
    if let Some(call) = &e.call {
        row.call = Some(Arc::new(call.clone()));
    }
}

/// Where a live row went.
enum Placed {
    /// Into the rows: whether it went to the end, and the deltas for rows it
    /// pushed out.
    Rows {
        at_end: bool,
        unloaded: Vec<DeltaKind>,
    },
    /// The window is detached: held until it reattaches.
    Held,
    /// Nowhere: it belongs to older history that is not loaded, and comes
    /// with its page.
    Unread,
}

impl Window {
    /// Delivered rows, oldest first.
    pub fn rows(&self) -> impl Iterator<Item = &Arc<MessageRow>> {
        self.rows.values()
    }

    /// Whether the window is stale.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    /// The newest known id.
    pub fn newest(&self) -> Option<MessageId> {
        self.rows.keys().next_back().copied()
    }

    /// Frames stop arriving: what is complete now ends at the newest row.
    fn interrupt(&mut self) {
        if self.coverage == Coverage::Whole {
            self.coverage = self.newest().map_or(Coverage::Never, Coverage::Through);
        }
    }

    /// Rows above `id` are known to be missing: the window is complete only
    /// up to it until a read lands.
    fn broken_above(&mut self, id: Option<MessageId>) {
        let at = id.map_or(Coverage::Never, Coverage::Through);
        let known = match self.coverage {
            Coverage::Whole => true,
            Coverage::Through(held) => id.is_none_or(|i| i < held),
            Coverage::Never => false,
        };
        if known {
            self.coverage = at;
        }
    }

    /// Where a revalidation starts filling the gap to the newest page.
    fn gap_from(&self) -> Option<MessageId> {
        match self.coverage {
            Coverage::Whole => self.newest(),
            Coverage::Through(id) => Some(id),
            Coverage::Never => None,
        }
    }
}

/// The signed-in user as the reducer needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    /// User id.
    pub id: UserId,
    /// Display name for echoes.
    pub name: Arc<str>,
}

/// A started revalidation: fetch this window's history for `generation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchTicket {
    /// The window.
    pub window: WindowKey,
    /// A second read of a window already shown: it says nothing when it
    /// brings nothing new.
    pub repeat: bool,
    /// Its generation when the fetch started.
    pub generation: u64,
    /// Read the history around this message instead of the newest page
    /// (a jump, `messages/around`).
    pub anchor: Option<MessageId>,
    /// The threads' live-change count when the fetch started.
    pub threads_from: u64,
    /// The newest message the window is complete up to: the fetch reads on
    /// from it until it meets the newest page.
    pub gap_from: Option<MessageId>,
    /// Read older pages down to this message instead of filling the gap:
    /// changes to the held rows may have been missed.
    pub recheck_from: Option<MessageId>,
    /// How many rows are held, for how far such a read may go.
    pub held: usize,
    /// The newest row held when the fetch started: one the fetched pages
    /// end below was deleted.
    pub held_to: Option<MessageId>,
    /// The newest message the unread counter had heard of at the start.
    pub heard: Option<MessageId>,
}

/// The per-session domain state.
#[derive(Debug, Default)]
pub struct DomainState {
    me: Option<Me>,
    channels: BTreeMap<ChannelId, Arc<ChannelRow>>,
    windows: BTreeMap<WindowKey, Window>,
    capabilities: Capabilities,
    voice: BTreeMap<UserId, VoiceStateRow>,
    voice_counts: RosterCounts,
    /// The latest `voice_e2ee_announce` of each peer, with the channel it
    /// was in when it announced (keys are per join).
    voice_keys: BTreeMap<UserId, (ChannelId, Arc<VoiceE2eeAnnounceIn>)>,
    /// What each peer in this user's voice channel watches and hears; those
    /// who do neither are left out.
    voice_watching: BTreeMap<UserId, VoiceWatching>,
    members: Members,
    server: ServerState,
    moderation: crate::moderation::ModerationChanges,
    threads: crate::threads::Threads,
    typing: TypingState,
    read: ReadTracker,
    dms: DmState,
    requests: RequestState,
    blocks: BlockState,
    outbox: Outbox,
    dm_list_stale: bool,
    visible_clock: u64,
    /// Source of page generations (see `Window::page_gen`).
    page_seq: u64,
    /// Source of revalidation generations (see `Window::fetch_gen`).
    fetch_seq: u64,
    /// Server clock minus device clock, ms.
    clock_offset_ms: i64,
    /// A jump to a window that is not open yet: applied when it opens.
    pending_jump: Option<(WindowKey, MessageId)>,
}

/// The rows of the messages of `w` not delivered yet, which stand at its end.
fn echo_rows(outbox: &Outbox, me: Option<&Me>, w: WindowKey) -> Vec<Arc<MessageRow>> {
    me.map_or_else(Vec::new, |me| {
        let rows = outbox.echoes_for(w.0, me.id, &me.name);
        rows.into_iter().map(Arc::new).collect()
    })
}

fn sorted_tree(channels: &BTreeMap<ChannelId, Arc<ChannelRow>>) -> Arc<[Arc<ChannelRow>]> {
    let mut v: Vec<Arc<ChannelRow>> = channels.values().cloned().collect();
    v.sort_by_key(|c| (c.category_position, c.category_id, c.position, c.id));
    v.into()
}

impl DomainState {
    /// Empty state.
    pub fn new() -> Self {
        Self::default()
    }

    /// The signed-in user.
    pub fn me(&self) -> Option<&Me> {
        self.me.as_ref()
    }

    /// Sets the signed-in user (from `auth_ok`).
    pub fn set_me(&mut self, me: Me) {
        self.me = Some(me);
    }

    /// Capabilities from the latest `ready`.
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    /// Members, presence, roles and timeouts.
    pub fn members(&self) -> &Members {
        &self.members
    }

    /// Policies, sidebar pins, categories, emoji and stickers.
    pub fn server(&self) -> &ServerState {
        &self.server
    }

    /// The moderation queues' counters, for the session's dispatch.
    pub fn moderation_mut(&mut self) -> &mut crate::moderation::ModerationChanges {
        &mut self.moderation
    }

    /// The server-wide reducer, for the session's dispatch.
    pub fn server_mut(&mut self) -> &mut ServerState {
        &mut self.server
    }

    /// `nsfw_ack`: the viewer's consent for a channel changed on another of
    /// their devices.
    pub fn apply_nsfw_ack(&mut self, channel: ChannelId, acknowledged: bool) -> Vec<DeltaKind> {
        let Some(old) = self.channels.get(&channel) else {
            return Vec::new();
        };
        if old.nsfw_acknowledged == acknowledged {
            return Vec::new();
        }
        let mut row = (**old).clone();
        row.nsfw_acknowledged = acknowledged;
        self.channels.insert(channel, Arc::new(row));
        vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }]
    }

    /// The channel a window belongs to: a thread's parent, else itself.
    pub fn channel_of(&self, channel: ChannelId) -> ChannelId {
        self.threads.get(channel).map_or(channel, |t| t.parent)
    }

    /// Whether `channel`, or the channel of thread `channel`, waits for the
    /// viewer to agree to its age restriction.
    pub fn age_gated(&self, channel: ChannelId) -> bool {
        self.channels
            .get(&self.channel_of(channel))
            .is_some_and(|c| c.needs_age_consent())
    }

    /// Drops the messages held of channels the viewer has not (or no
    /// longer) agreed to view.
    pub fn unload_age_gated(&mut self) -> Vec<DeltaKind> {
        let closed: Vec<WindowKey> = (self.windows.keys())
            .filter(|w| self.age_gated(w.0))
            .copied()
            .collect();
        closed.into_iter().flat_map(|w| self.unload(w)).collect()
    }

    /// The member reducer, for the session's dispatch.
    pub fn members_mut(&mut self) -> &mut Members {
        &mut self.members
    }

    /// `member_ban`, `user_update` and the like go through
    /// [`DomainState::members_mut`]; a `user_update` of the signed-in user
    /// also renames their echoes.
    pub fn apply_user_update(&mut self, u: &owncord_proto::payloads::UserUpdate) -> Vec<DeltaKind> {
        let mut out = self.members.apply_user_update(u);
        if self.dms.user_update(u) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        if let Some(me) = self.me.as_mut()
            && me.id == u.user_id
        {
            // From the frame itself: the member list may not hold the
            // signed-in user (an empty or older `ready`).
            me.name = match &u.display_name {
                Some(Some(n)) if !is_blank(&clean_name(n)) => clean_name(n),
                Some(_) => clean_name(&u.username),
                None => self
                    .members
                    .get(u.user_id)
                    .map_or_else(|| Arc::clone(&me.name), |r| Arc::clone(&r.name)),
            };
        }
        out
    }

    /// `typing` at `now`; the signed-in user's own frames are ignored.
    pub fn apply_typing(
        &mut self,
        channel: ChannelId,
        user: UserId,
        now: Instant,
    ) -> Vec<DeltaKind> {
        if self.me.as_ref().is_some_and(|me| me.id == user) {
            return Vec::new();
        }
        self.typing.typing(channel, user, now)
    }

    /// Typing entries whose time is up at `now`.
    pub fn expire_typing(&mut self, now: Instant) -> Vec<DeltaKind> {
        self.typing.expire(now)
    }

    /// The panes as read state sees them.
    pub fn set_read_panes(&mut self, panes: ReadPanes) -> Vec<DeltaKind> {
        self.read.set_panes(panes);
        self.read_sync()
    }

    /// Another server is on screen: nothing of this one is being read, and
    /// a channel marked unread is no longer held.
    pub fn leave_reading(&mut self) {
        self.read.release_all();
    }

    /// Marks every channel of the server and every followed thread as read;
    /// DMs keep their counters.
    pub fn mark_channels_read(&mut self) -> Vec<DeltaKind> {
        let read = &mut self.read;
        let followed: Vec<ChannelId> = read.followed().collect();
        (self.channels.keys().copied().chain(followed))
            .filter_map(|c| read.mark(c))
            .collect()
    }

    /// Reads each conversation being read up to the newest row its window
    /// shows, once the window is live and misses nothing below that row.
    fn read_sync(&mut self) -> Vec<DeltaKind> {
        let reading: Vec<ChannelId> = self.read.reading().collect();
        let mut out = Vec::new();
        for c in reading {
            let Some(win) = self
                .windows
                .get(&WindowKey(c))
                .filter(|w| !w.stale && w.newer == HistoryEdge::End)
                .filter(|w| w.coverage == Coverage::Whole)
            else {
                continue;
            };
            let shown = win.rows.keys().next_back().copied();
            out.extend(self.read.sync(c, shown));
        }
        out
    }

    /// The reader saw `channel` up to `id` ([`ReadTracker::seen`]). Past a
    /// place where messages may be missing nothing counts as seen.
    pub fn seen(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let id = match self.windows.get(&WindowKey(channel)).map(|w| w.coverage) {
            Some(Coverage::Through(whole)) => id.min(whole),
            Some(Coverage::Never) => return None,
            Some(Coverage::Whole) | None => id,
        };
        self.read.seen(channel, id)
    }

    /// The viewer marks `channel` as read (see [`crate::read_state`]).
    pub fn mark_read(&mut self, channel: ChannelId) -> Option<DeltaKind> {
        self.read.mark(channel)
    }

    /// A mark that could not be written goes back in the queue.
    pub fn requeue_mark(&mut self, channel: ChannelId, id: owncord_proto::MessageId) {
        self.read.requeue(channel, id);
    }

    /// See [`crate::read_state::ReadTracker::take_last_marks`].
    pub fn take_last_marks(&mut self) -> Vec<(ChannelId, owncord_proto::MessageId)> {
        self.read.take_last_marks()
    }

    /// `channel` is being marked unread: nothing in it is read until the
    /// reader comes back to it.
    pub fn hold_unread(&mut self, channel: ChannelId) {
        self.read.hold(channel);
    }

    /// The channel was not marked unread after all.
    pub fn release_unread(&mut self, channel: ChannelId) -> Vec<DeltaKind> {
        self.read.release(channel);
        self.read_sync()
    }

    /// `read_state`.
    pub fn apply_read_state(&mut self, r: &owncord_proto::payloads::ReadState) -> Vec<DeltaKind> {
        self.read.read_state(r)
    }

    /// `mention_count`.
    pub fn apply_mention_count(&mut self, channel: ChannelId, count: u32) -> Vec<DeltaKind> {
        self.read.mention_count(channel, count)
    }

    /// `channel_activity`.
    pub fn apply_channel_activity(
        &mut self,
        entries: &[owncord_proto::payloads::ActivityEntry],
    ) -> Vec<DeltaKind> {
        self.read.activity(entries)
    }

    /// When queued `mark_read`s may go out.
    pub fn next_mark_at(&self) -> Option<Instant> {
        self.read.next_mark_at()
    }

    /// The `mark_read`s due at `now`.
    pub fn take_marks(&mut self, now: Instant) -> Vec<(ChannelId, owncord_proto::MessageId)> {
        self.read.take_marks(now)
    }

    /// Whether the reader keeps `channel`'s counters at zero (it is read).
    pub fn is_reading(&self, channel: ChannelId) -> bool {
        self.read.is_reading(channel)
    }

    /// A channel's unread counters.
    pub fn unread(&self, channel: ChannelId) -> Option<crate::rows::UnreadRow> {
        self.read.get(channel)
    }

    /// Clears every typing set (the connection dropped).
    pub fn clear_typing(&mut self) -> Vec<DeltaKind> {
        self.typing.clear()
    }

    /// When the next typing entry ends.
    pub fn next_typing_expiry(&self) -> Option<Instant> {
        self.typing.next_expiry()
    }

    /// `member_ban`: the member leaves and stops typing.
    pub fn apply_ban(&mut self, user: UserId) -> Vec<DeltaKind> {
        let mut out = self.typing.user_gone(user);
        out.extend(self.members.apply_ban(user));
        out
    }

    /// The outbox.
    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// The outbox, for the session's send path.
    pub fn outbox_mut(&mut self) -> &mut Outbox {
        &mut self.outbox
    }

    /// Server clock offset in ms.
    pub fn clock_offset_ms(&self) -> i64 {
        self.clock_offset_ms
    }

    /// The window, if open.
    pub fn window(&self, w: WindowKey) -> Option<&Window> {
        self.windows.get(&w)
    }

    /// Every open window key.
    pub fn window_keys(&self) -> Vec<WindowKey> {
        self.windows.keys().copied().collect()
    }

    /// The voice roster: who is in which voice channel.
    pub fn voice_roster(&self) -> Vec<VoiceStateRow> {
        self.voice_rows().cloned().collect()
    }

    /// The rows of the voice roster, by user id.
    pub fn voice_rows(&self) -> impl Iterator<Item = &VoiceStateRow> {
        self.voice.values()
    }

    /// The stored announces of peers still in the channel they announced
    /// in, each with its identity key filled in
    /// ([`DomainState::voice_announce_with_identity`]).
    pub fn voice_keys(&self) -> Vec<Arc<VoiceE2eeAnnounceIn>> {
        self.voice_keys
            .values()
            .map(|(_, a)| self.voice_announce_with_identity(a))
            .collect()
    }

    /// The identity key filled into each stored announce that carries none
    /// of its own, by peer.
    pub fn voice_identity_fills(&self) -> Vec<(UserId, Option<String>)> {
        self.voice_keys
            .iter()
            .filter(|(_, (_, a))| a.identity_public_key.is_none())
            .map(|(u, (_, a))| {
                let filled = self.voice_announce_with_identity(a);
                (*u, filled.identity_public_key.clone())
            })
            .collect()
    }

    /// The stored announce of `user`, identity key filled in.
    pub fn voice_key_of(&self, user: UserId) -> Option<Arc<VoiceE2eeAnnounceIn>> {
        self.voice_keys
            .get(&user)
            .map(|(_, a)| self.voice_announce_with_identity(a))
    }

    /// `announce` as the voice engine verifies it: an announce without its
    /// own `identity_public_key` gets the member's published key, as the
    /// protocol's verify rule says. A key the announce carries is kept, and
    /// so is an announce whose member has none (or one past the server's
    /// limits). Filled when read, so a key published after the announce is
    /// used by the next resync.
    pub fn voice_announce_with_identity(
        &self,
        announce: &Arc<VoiceE2eeAnnounceIn>,
    ) -> Arc<VoiceE2eeAnnounceIn> {
        if announce.identity_public_key.is_some() {
            return Arc::clone(announce);
        }
        let Some(key) = self
            .members
            .get(announce.user_id)
            .and_then(|m| m.identity_public_key.as_deref())
        else {
            return Arc::clone(announce);
        };
        let mut filled = (**announce).clone();
        filled.identity_public_key = Some(key.to_owned());
        if filled.within_limits() {
            Arc::new(filled)
        } else {
            Arc::clone(announce)
        }
    }

    /// The channel tree.
    pub fn channel_tree(&self) -> Arc<[Arc<ChannelRow>]> {
        sorted_tree(&self.channels)
    }

    /// Shows a warm start before the first `ready` (D-194): its channels
    /// and their counters. Ignored once the state holds channels.
    pub fn seed_warm(&mut self, warm: &crate::warm::WarmStart) -> Vec<DeltaKind> {
        if !self.channels.is_empty() || warm.channels.is_empty() {
            return Vec::new();
        }
        for c in &warm.channels {
            self.channels.insert(c.id, Arc::new(c.clone()));
        }
        let mut out = vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }];
        for (c, row) in &warm.unread {
            if self.channels.contains_key(c) {
                out.extend(self.read.seed(*c, *row));
            }
        }
        out
    }

    /// The warm start to save: the tree (at most
    /// [`owncord_persist::MAX_SNAPSHOT_CHANNELS`] rows), its counters, and
    /// `last_channel` when it is still in the tree. The status part is the
    /// session's to fill in.
    pub fn warm_start(&self, last_channel: Option<ChannelId>) -> crate::warm::WarmStart {
        let channels: Vec<ChannelRow> = self
            .channel_tree()
            .iter()
            .take(owncord_persist::MAX_SNAPSHOT_CHANNELS)
            .map(|c| crate::warm::WarmStart::kept(c))
            .collect();
        let unread = channels
            .iter()
            .filter_map(|c| self.read.get(c.id).map(|u| (c.id, u)))
            .collect();
        let last_channel = last_channel.filter(|c| channels.iter().any(|r| r.id == *c));
        crate::warm::WarmStart {
            channels,
            unread,
            last_channel,
            idle_chosen: false,
            status_timer: None,
        }
    }

    // ----- channels -------------------------------------------------------

    /// `ready`: replaces channels by diff (unchanged rows keep their `Arc`),
    /// capabilities, the voice roster and the clock. Windows of channels that
    /// are gone are dropped.
    pub fn apply_ready(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
    ) -> Vec<DeltaKind> {
        self.apply_ready_with_members(channels, capabilities, voice, clock_offset_ms, None)
    }

    /// [`DomainState::apply_ready`] plus the member side, all in one delta
    /// group: channels first, then members, roles and timeouts.
    pub fn apply_ready_with_members(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
        members: Option<ReadyMembers<'_>>,
    ) -> Vec<DeltaKind> {
        self.apply_ready_all(
            channels,
            capabilities,
            voice,
            clock_offset_ms,
            members,
            None,
        )
    }

    /// The whole `ready`: [`DomainState::apply_ready_with_members`] plus the
    /// open DMs when `dms` is given (`None` keeps the DMs held).
    pub fn apply_ready_all(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
        members: Option<ReadyMembers<'_>>,
        dms: Option<&[DmSummary]>,
    ) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut next = BTreeMap::new();
        for c in channels {
            let row = ChannelRow::from_wire(c);
            let kept = match self.channels.get(&c.id) {
                Some(old) if **old == row => Arc::clone(old),
                _ => Arc::new(row),
            };
            next.insert(c.id, kept);
        }
        let removed: Vec<ChannelId> = self
            .channels
            .keys()
            .filter(|id| !next.contains_key(id))
            .copied()
            .collect();
        let changed = !removed.is_empty()
            || next.len() != self.channels.len()
            || next.iter().any(|(id, row)| {
                self.channels
                    .get(id)
                    .is_none_or(|old| !Arc::ptr_eq(old, row))
            });
        for id in removed {
            self.windows.remove(&WindowKey(id));
            self.typing.channel_gone(id);
            self.read.channel_gone(id);
            out.extend(self.drop_threads_of(id));
            out.push(DeltaKind::ChannelRemoved { channel: id });
        }
        self.channels = next;
        // An empty list is told too: that is how a server without channels
        // is known from one whose list is still to come.
        if changed || channels.is_empty() {
            out.push(DeltaKind::ChannelTreeChanged {
                channels: self.channel_tree(),
            });
        }
        self.capabilities = capabilities;
        let voice: BTreeMap<UserId, VoiceStateRow> =
            voice.iter().map(|v| (v.user_id, v.clone())).collect();
        let voice_changed = voice != self.voice;
        for row in voice.values() {
            self.note_voice_join(row);
        }
        self.voice = voice;
        self.retain_voice_keys();
        if let Some(offset) = clock_offset_ms {
            self.clock_offset_ms = offset;
            self.members.set_clock_offset(offset);
        }
        // Typing is not replayed: whatever was shown before is stale.
        out.extend(self.typing.clear());
        if let Some(m) = members {
            out.extend(self.members.apply_ready(m));
        }
        if voice_changed {
            self.voice_counts.resyncs += 1;
            out.push(self.voice_roster_changed());
        }
        let seeds: Vec<(ChannelId, UnreadRow)> = match dms {
            Some(list) => {
                out.extend(self.replace_dms(list));
                list.iter()
                    .map(|s| (s.channel_id, crate::dms::unread_of(s)))
                    .collect()
            }
            None => self
                .dms
                .list()
                .iter()
                .filter_map(|r| self.read.get(r.id).map(|u| (r.id, u)))
                .collect(),
        };
        out.extend(self.read.ready_with(channels, &seeds));
        out.extend(self.read_sync());
        out
    }

    // ----- DMs ------------------------------------------------------------

    /// Every open DM, most recent first.
    pub fn dm_list(&self) -> Arc<[Arc<DmRow>]> {
        self.dms.list()
    }

    /// The open DM `channel`.
    pub fn dm(&self, channel: ChannelId) -> Option<&Arc<DmRow>> {
        self.dms.get(channel)
    }

    /// Whether `channel` is an open DM.
    pub fn is_open_dm(&self, channel: ChannelId) -> bool {
        self.dms.contains(channel)
    }

    /// Replaces the DM rows; closed DMs lose their window, typing and
    /// counters. Counters are seeded by the caller.
    fn replace_dms(&mut self, list: &[DmSummary]) -> Vec<DeltaKind> {
        let diff = self.dms.replace(list);
        let mut out = Vec::new();
        for c in diff.removed {
            out.extend(self.drop_dm(c));
        }
        if diff.changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    fn drop_dm(&mut self, c: ChannelId) -> Vec<DeltaKind> {
        self.windows.remove(&WindowKey(c));
        self.typing.channel_gone(c);
        self.read.channel_gone(c);
        vec![DeltaKind::ChannelRemoved { channel: c }]
    }

    /// Whether `channel` is a channel, thread or open DM of this session.
    pub fn has_conversation(&self, channel: ChannelId) -> bool {
        self.channels.contains_key(&channel)
            || self.dms.contains(channel)
            || self.threads.get(channel).is_some()
    }

    /// Whether a DM's last line was deleted since this was last asked: the
    /// list has to be read again for the message before it.
    pub fn take_dm_list_stale(&mut self) -> bool {
        std::mem::take(&mut self.dm_list_stale)
    }

    /// How many DMs closed so far: taken before a `GET /dms` starts, so
    /// [`DomainState::apply_dm_list`] can tell which closes it missed.
    pub fn dm_closes(&self) -> u64 {
        self.dms.closes()
    }

    /// The close and `dm_channel_open` counts now: taken before a group
    /// route is called, so [`DomainState::apply_dm_reply`] can tell what
    /// the frames already said.
    pub fn dm_marks(&self) -> DmMarks {
        DmMarks {
            closes: self.dms.closes(),
            opens: self.dms.opens(),
        }
    }

    /// The summary a group route answered with: applied like a
    /// `dm_channel_open` (so the caller sees the change before the frame),
    /// unless the group closed since `marks` (it must not come back) or a
    /// `dm_channel_open` for it arrived since (the frame is at least as new
    /// as the reply, and a reply that lost the race would undo it).
    pub fn apply_dm_reply(&mut self, s: &DmSummary, marks: DmMarks) -> Vec<DeltaKind> {
        if self.dms.opened_since(s.channel_id, marks.opens) {
            return Vec::new();
        }
        self.merge_dms(std::slice::from_ref(s), marks.closes, false)
    }

    /// `GET /api/v1/dms`, read while frames kept arriving: merged, not
    /// replaced. Each summary is applied like a `dm_channel_open` (a held
    /// DM keeps a newer last line and its live counters), a DM closed after
    /// `closes_before` stays closed, and nothing is removed (closes arrive
    /// as frames; `ready` replaces the list).
    pub fn apply_dm_list(&mut self, list: &[DmSummary], closes_before: u64) -> Vec<DeltaKind> {
        self.merge_dms(list, closes_before, true)
    }

    fn merge_dms(&mut self, list: &[DmSummary], closes_before: u64, whole: bool) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut changed = false;
        for s in list {
            if self.dms.closed_since(s.channel_id, closes_before) {
                continue;
            }
            let (c, added) = self.dms.open(s);
            changed |= c;
            if added || self.read.get(s.channel_id).is_none() {
                out.extend(self.read.seed(s.channel_id, crate::dms::unread_of(s)));
            }
        }
        if whole {
            changed |= self.dms.place(list);
        }
        if changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// `dm_channel_open`. A DM new to the list takes the summary's
    /// counters; one already held keeps its live ones (the summary of an
    /// open DM carries no read pointer).
    pub fn apply_dm_open(&mut self, s: &DmSummary) -> Vec<DeltaKind> {
        self.dms.note_frame(s.channel_id);
        let (changed, added) = self.dms.open(s);
        let mut out = Vec::new();
        if added || self.read.get(s.channel_id).is_none() {
            out.extend(self.read.seed(s.channel_id, crate::dms::unread_of(s)));
        }
        if changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// `dm_channel_close`.
    pub fn apply_dm_close(&mut self, c: ChannelId) -> Vec<DeltaKind> {
        if !self.dms.close(c) {
            return Vec::new();
        }
        let mut out = self.drop_dm(c);
        out.push(DeltaKind::DmsChanged {
            dms: self.dms.list(),
        });
        out
    }

    // ----- DM message requests ---------------------------------------------

    /// The waiting message requests, newest first.
    pub fn request_list(&self) -> Arc<[Arc<RequestRow>]> {
        self.requests.list()
    }

    /// One waiting request.
    pub fn request(&self, id: DmRequestId) -> Option<Arc<RequestRow>> {
        self.requests.get(id).cloned()
    }

    /// Starts a `GET /dm-requests` read (every connection: the frame is
    /// not replayed). It supersedes every read begun before it.
    pub fn begin_request_read(&mut self) -> (RequestRead, Vec<DeltaKind>) {
        let was = self.requests.inbox();
        let read = self.requests.begin_read();
        (read, self.inbox_delta(was))
    }

    /// The inbox read failed.
    pub fn request_read_failed(&mut self, read: RequestRead) -> Vec<DeltaKind> {
        let was = self.requests.inbox();
        self.requests.read_failed(read);
        self.inbox_delta(was)
    }

    fn inbox_delta(&self, was: InboxState) -> Vec<DeltaKind> {
        let state = self.requests.inbox();
        if state == was {
            Vec::new()
        } else {
            vec![DeltaKind::DmInboxChanged { state }]
        }
    }

    /// The inbox read finished: see [`RequestState::apply_list`].
    pub fn apply_request_list(
        &mut self,
        read: RequestRead,
        list: &DmRequestList,
    ) -> Vec<DeltaKind> {
        let was = self.requests.inbox();
        let changed = self.requests.apply_list(read, &list.requests);
        let mut out = self.requests_delta(changed);
        out.extend(self.inbox_delta(was));
        out
    }

    /// A `dm_request` frame.
    pub fn apply_dm_request(&mut self, f: &DmRequest) -> Vec<DeltaKind> {
        let changed = self.requests.apply_frame(f);
        self.requests_delta(changed)
    }

    /// The server took a decision on `id` (its 200): the request no longer
    /// waits, whatever frame follows.
    pub fn apply_request_decided(&mut self, id: DmRequestId) -> Vec<DeltaKind> {
        let changed = self.requests.apply_decided(id);
        self.requests_delta(changed)
    }

    fn requests_delta(&self, changed: bool) -> Vec<DeltaKind> {
        if changed {
            vec![DeltaKind::DmRequestsChanged {
                requests: self.requests.list(),
            }]
        } else {
            Vec::new()
        }
    }

    // ----- blocked users ---------------------------------------------------

    /// Whether the signed-in user has blocked `user`.
    pub fn is_blocked(&self, user: UserId) -> bool {
        self.blocks.contains(user)
    }

    /// Starts a `GET /blocks` read.
    pub fn begin_block_read(&mut self) -> BlockRead {
        self.blocks.begin_read()
    }

    /// The read landed: see [`BlockState::apply_list`].
    pub fn apply_block_list(&mut self, read: BlockRead, list: &[UserId]) -> Vec<DeltaKind> {
        let changed = self.blocks.apply_list(read, list);
        self.blocks_delta(changed)
    }

    /// A block or unblock of `user` goes out.
    pub fn begin_block_write(&mut self, user: UserId) {
        self.blocks.begin_write(user);
    }

    /// It was answered: see [`BlockState::end_write`].
    pub fn end_block_write(&mut self, user: UserId) -> bool {
        self.blocks.end_write(user)
    }

    /// The server took a block or unblock of `user`.
    pub fn apply_block(&mut self, user: UserId, blocked: bool) -> Vec<DeltaKind> {
        let changed = self.blocks.apply(user, blocked);
        self.blocks_delta(changed)
    }

    fn blocks_delta(&self, changed: bool) -> Vec<DeltaKind> {
        if changed {
            vec![DeltaKind::BlocksChanged {
                users: self.blocks.list(),
            }]
        } else {
            Vec::new()
        }
    }

    /// `channel_create` or `channel_update`.
    pub fn apply_channel_upsert(&mut self, c: &ReadyChannel) -> Vec<DeltaKind> {
        // A channel that appears while connected starts with counters, or
        // nothing in it would count or be marked read.
        let counted = !self.channels.contains_key(&c.id)
            && matches!(
                c.kind,
                ChannelKind::Text | ChannelKind::Voice | ChannelKind::Announcement
            )
            && self.read.get(c.id).is_none();
        let row = match self.channels.get(&c.id) {
            Some(old) => old.updated_by(c),
            None => ChannelRow::from_wire(c),
        };
        if self.channels.get(&c.id).is_some_and(|old| **old == row) {
            return Vec::new();
        }
        self.channels.insert(c.id, Arc::new(row));
        let mut out = vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }];
        if counted {
            out.extend(self.read.seed(
                c.id,
                UnreadRow {
                    unread: c.unread_count.unwrap_or(0),
                    mentions: c.mention_count.unwrap_or(0),
                    last_read: c.last_read_message_id,
                    last_message: c.last_message_id,
                },
            ));
            out.extend(self.read_sync());
        }
        out
    }

    /// `channel_delete`.
    pub fn apply_channel_delete(&mut self, id: ChannelId) -> Vec<DeltaKind> {
        let had_typing = self.typing.channel_gone(id);
        self.read.channel_gone(id);
        let had = self.channels.remove(&id).is_some();
        let had_window = self.windows.remove(&WindowKey(id)).is_some();
        let mut out = self.drop_threads_of(id);
        if had || had_window {
            out.push(DeltaKind::ChannelRemoved { channel: id });
        } else if had_typing {
            out.push(DeltaKind::TypingChanged {
                channel: id,
                users: Arc::from([]),
            });
        }
        out
    }

    // ----- voice roster ---------------------------------------------------

    /// The voice channel `user` is in, as the roster shows it.
    pub fn voice_channel_of(&self, user: UserId) -> Option<ChannelId> {
        self.voice.get(&user).map(|v| v.channel_id)
    }

    /// Who is in the voice channel `channel`.
    pub fn voice_users_in(&self, channel: ChannelId) -> impl Iterator<Item = UserId> + '_ {
        self.voice
            .values()
            .filter(move |v| v.channel_id == channel)
            .map(|v| v.user_id)
    }

    /// `voice_state`. Returns whether the roster changed (then the session
    /// sends [`DomainState::voice_roster_changed`]).
    pub fn apply_voice_state(&mut self, row: &VoiceStateRow) -> bool {
        self.note_voice_join(row);
        self.list_voice_state(row)
    }

    /// The row of somebody who was in the channel when the user joined it:
    /// [`DomainState::apply_voice_state`], but no join.
    pub fn list_voice_state(&mut self, row: &VoiceStateRow) -> bool {
        if self.voice.get(&row.user_id) == Some(row) {
            return false;
        }
        self.voice.insert(row.user_id, row.clone());
        self.retain_voice_keys();
        true
    }

    /// Before `row` is applied: counts it when it brings somebody else into
    /// a channel.
    fn note_voice_join(&mut self, row: &VoiceStateRow) {
        if self.voice_channel_of(row.user_id) != Some(row.channel_id)
            && self.me.as_ref().is_none_or(|me| me.id != row.user_id)
        {
            self.voice_counts.joined(row.channel_id);
        }
    }

    /// The whole voice roster as a delta.
    pub fn voice_roster_changed(&self) -> DeltaKind {
        DeltaKind::VoiceRosterChanged {
            roster: self.voice.values().cloned().collect(),
            counts: self.voice_counts.clone(),
        }
    }

    /// `voice_e2ee_announce`, live or from `voice_roster`. Kept only for
    /// another user the roster shows in this user's voice channel; returns
    /// whether it was kept.
    pub fn apply_voice_announce(&mut self, announce: Arc<VoiceE2eeAnnounceIn>) -> bool {
        let Some(me) = self.me.as_ref().map(|m| m.id) else {
            return false;
        };
        let channel_of = |u: &UserId| self.voice.get(u).map(|v| v.channel_id);
        let Some(channel) = channel_of(&announce.user_id)
            .filter(|c| announce.user_id != me && channel_of(&me) == Some(*c))
        else {
            return false;
        };
        self.voice_keys
            .insert(announce.user_id, (channel, announce));
        true
    }

    /// `voice_watching`, live or from `voice_roster`: kept only for another
    /// user in this user's voice channel.
    pub fn apply_voice_watching(&mut self, mut watching: VoiceWatching) {
        let user = watching.user_id;
        let Some(me) = self.me.as_ref().map(|m| m.id).filter(|me| *me != user) else {
            return;
        };
        let channel_of = |u: &UserId| self.voice.get(u).map(|v| v.channel_id);
        if channel_of(&user).is_none() || channel_of(&user) != channel_of(&me) {
            return;
        }
        watching.user_ids.truncate(MAX_WATCHED);
        if watching.user_ids.is_empty() && watching.music_id.is_none() {
            self.voice_watching.remove(&user);
        } else {
            self.voice_watching.insert(user, watching);
        }
    }

    /// The server says it all again after a resume.
    pub fn forget_voice_watching(&mut self) {
        self.voice_watching.clear();
    }

    /// What the peers in this user's voice channel watch and hear.
    pub fn voice_watching(&self) -> Arc<[VoiceWatching]> {
        self.voice_watching.values().cloned().collect()
    }

    /// Drops the keys and the watch sets of peers that left voice or changed
    /// channel, and all of them once this user is out of the channel they
    /// were stored for.
    fn retain_voice_keys(&mut self) {
        let mine = self
            .me
            .as_ref()
            .and_then(|m| self.voice.get(&m.id))
            .map(|v| v.channel_id);
        let voice = &self.voice;
        self.voice_keys.retain(|user, (channel, _)| {
            Some(*channel) == mine && voice.get(user).is_some_and(|v| v.channel_id == *channel)
        });
        self.voice_watching
            .retain(|user, _| mine.is_some() && voice.get(user).map(|v| v.channel_id) == mine);
    }

    /// `voice_leave` broadcast. Returns whether the roster changed.
    pub fn apply_voice_left(&mut self, channel: ChannelId, user: UserId) -> bool {
        if self
            .voice
            .get(&user)
            .is_some_and(|v| v.channel_id == channel)
        {
            self.voice.remove(&user);
            self.retain_voice_keys();
            true
        } else {
            false
        }
    }

    /// Forgets who is in the call of the group `channel`, which the viewer
    /// just left or came back to: nobody told this session who left the call
    /// in between. The call the viewer is in stays. Returns whether anybody
    /// was forgotten.
    pub fn forget_call(&mut self, channel: ChannelId) -> bool {
        let me = self.me.as_ref().map(|m| m.id);
        if me.is_some_and(|me| self.voice_channel_of(me) == Some(channel)) {
            return false;
        }
        let before = self.voice.len();
        self.voice.retain(|_, v| v.channel_id != channel);
        let forgot = self.voice.len() != before;
        if forgot {
            self.retain_voice_keys();
        }
        forgot
    }

    // ----- windows --------------------------------------------------------

    /// Opens `w` if needed and marks it visible now.
    pub fn open_window(&mut self, w: WindowKey, dm: bool) {
        self.visible_clock = self.visible_clock.saturating_add(1);
        let clock = self.visible_clock;
        let win = self.windows.entry(w).or_insert_with(|| Window {
            stale: true,
            needs_fetch: true,
            newer: HistoryEdge::End,
            ..Window::default()
        });
        win.dm = dm;
        win.last_visible = clock;
        if let Some((pw, id)) = self.pending_jump
            && pw == w
        {
            self.pending_jump = None;
            win.anchor = Some(id);
            win.jump_owed = true;
        }
    }

    /// Drops every window with its rows: another server is on screen. The
    /// view dropped them too, so there is nothing to tell it.
    pub fn close_windows(&mut self) {
        self.windows.clear();
    }

    /// Drops window `w` with its rows. The view holds the same rows: told,
    /// it frees them too.
    fn unload(&mut self, w: WindowKey) -> Vec<DeltaKind> {
        let Some(win) = self.windows.remove(&w).filter(|win| !win.rows.is_empty()) else {
            return Vec::new();
        };
        let keys = win.rows.keys().map(|id| MessageKey::Server(*id)).collect();
        vec![
            DeltaKind::MessagesUnloaded { window: w, keys },
            // Opened again, it is loading, not an empty channel.
            DeltaKind::HistoryChanged {
                window: w,
                older: HistoryEdge::More,
                newer: HistoryEdge::End,
            },
        ]
    }

    /// Marks a window stale (it lost its subscription) and trims the recent
    /// cache. Returns the deltas.
    pub fn mark_stale(&mut self, w: WindowKey, visible: &[WindowKey]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        if let Some(win) = self.windows.get_mut(&w) {
            // DMs arrive without a subscription.
            if !win.dm {
                win.interrupt();
                win.unseen_changes = true;
            }
            if !win.stale {
                win.stale = true;
                out.push(DeltaKind::WindowFreshness {
                    window: w,
                    stale: true,
                });
            }
        }
        // Keep at most CACHED_WINDOWS non-visible windows, trimmed.
        let mut hidden: Vec<(u64, WindowKey)> = self
            .windows
            .iter()
            .filter(|(k, _)| !visible.contains(k))
            .map(|(k, v)| (v.last_visible, *k))
            .collect();
        hidden.sort();
        while hidden.len() > CACHED_WINDOWS {
            let (_, k) = hidden.remove(0);
            out.extend(self.unload(k));
        }
        for (_, k) in hidden {
            // A window with an older page in flight keeps its rows until
            // the page lands.
            if let Some(win) = self.windows.get_mut(&k)
                && win.older != HistoryEdge::Loading
            {
                win.history = false;
                let mut keys = Vec::new();
                while win.rows.len() > CACHED_ROWS {
                    if let Some((id, _)) = win.rows.pop_first() {
                        keys.push(MessageKey::Server(id));
                    }
                    win.older = HistoryEdge::More;
                    win.cursor_older = None;
                }
                if !keys.is_empty() {
                    out.push(DeltaKind::MessagesUnloaded { window: k, keys });
                    out.push(win.edges(k));
                }
            }
        }
        out
    }

    /// The connection is gone: each window is complete up to what it holds.
    pub fn connection_lost(&mut self) {
        for win in self.windows.values_mut() {
            win.whole_at_drop |= win.coverage == Coverage::Whole;
            win.interrupt();
        }
        self.read.connection_lost();
    }

    /// The server replays nothing (a full resync): any window may have
    /// missed messages, edits and deletes.
    pub fn frames_lost(&mut self) {
        for win in self.windows.values_mut() {
            win.whole_at_drop = false;
            win.interrupt();
            win.unseen_changes = true;
        }
    }

    /// A resume replays every DM frame: DM windows that were whole when the
    /// connection dropped are whole again.
    pub fn dms_replayed(&mut self) {
        for win in self.windows.values_mut() {
            if win.dm && std::mem::take(&mut win.whole_at_drop) {
                win.coverage = Coverage::Whole;
            }
        }
    }

    /// Records an activity hint for an open window.
    pub fn hint_activity(&mut self, w: WindowKey, message: MessageId) {
        if let Some(win) = self.windows.get_mut(&w) {
            win.hinted.insert(message);
            while win.hinted.len() > MAX_HINTS {
                win.hinted.pop_first();
            }
        }
    }

    /// Whether a hint named a message `w` should hold and does not, while
    /// nothing is reading: the window needs a revalidation. Answers once per
    /// hint.
    pub fn take_behind(&mut self, w: WindowKey) -> bool {
        let Some(win) = self.windows.get_mut(&w) else {
            return false;
        };
        if win.fetching || win.detached() {
            return false;
        }
        let oldest = win.rows.keys().next().copied();
        let hinted = std::mem::take(&mut win.hinted);
        let missing = hinted.iter().copied().find(|id| {
            oldest.is_none_or(|o| *id > o)
                && !win.rows.contains_key(id)
                && !win.recent_deletes.contains(id)
        });
        let Some(id) = missing else {
            return false;
        };
        win.broken_above(win.rows.range(..id).next_back().map(|(k, _)| *k));
        true
    }

    /// Starts a revalidation of `w`: bumps its generation. `None` when the
    /// window is not open.
    pub fn begin_fetch(&mut self, w: WindowKey) -> Option<FetchTicket> {
        let win = self.windows.get_mut(&w)?;
        // From a counter shared by all windows: a reply for a window that
        // was closed and opened again never matches the new one.
        self.fetch_seq = self.fetch_seq.wrapping_add(1);
        win.fetch_gen = self.fetch_seq;
        win.fetching = true;
        win.deleted_during_fetch.clear();
        win.fetch_edits_from = win.edit_seq;
        // A page in flight would land on rows the revalidation replaces.
        self.page_seq = self.page_seq.wrapping_add(1);
        win.page_gen = self.page_seq;
        win.cursor_older = None;
        win.cursor_newer = None;
        let failed = win.rows.is_empty() && win.older == HistoryEdge::Failed;
        if win.older == HistoryEdge::Loading || failed {
            win.older = HistoryEdge::More;
        }
        if win.newer == HistoryEdge::Loading {
            win.newer = HistoryEdge::More;
        }
        // A detached window without a jump is replaced by the newest page.
        let replaced = win.detached() && win.anchor.is_none();
        Some(FetchTicket {
            heard: self.read.last_message(w.0),
            window: w,
            repeat: false,
            generation: win.fetch_gen,
            anchor: win.anchor,
            threads_from: self.threads.mark(),
            gap_from: win.gap_from().filter(|_| !replaced),
            recheck_from: win
                .unseen_changes
                .then(|| win.rows.keys().next().copied())
                .flatten()
                .filter(|_| !replaced),
            held: win.rows.len(),
            held_to: win.newest(),
        })
    }

    /// The history edges of `w` (older, newer).
    pub fn history_edges(&self, w: WindowKey) -> Option<(HistoryEdge, HistoryEdge)> {
        self.windows.get(&w).map(|win| (win.older, win.newer))
    }

    /// The history edges of `w` as a delta.
    pub fn edges_delta(&self, w: WindowKey) -> Option<DeltaKind> {
        self.windows.get(&w).map(|win| win.edges(w))
    }

    /// Whether `w` is detached from the live tail (deep in history).
    pub fn is_detached(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(Window::detached)
    }

    /// Whether `w` is a DM window.
    pub fn is_dm(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.dm)
    }

    /// Whether `w` waits for a read to vouch for its rows again.
    pub fn is_stale(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(Window::is_stale)
    }

    /// Whether `w` shows rows that may miss messages, at the live tail, and
    /// nothing is reading them.
    pub fn is_behind(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| {
            !win.fetching
                && !(win.needs_fetch && win.rows.is_empty())
                && !win.detached()
                && win.coverage != Coverage::Whole
        })
    }

    /// `w` shows old history and the reader wants the present, which nothing
    /// can read now: the next connection does.
    pub fn owe_present(&mut self, w: WindowKey) {
        if let Some(win) = self.windows.get_mut(&w).filter(|win| win.detached()) {
            win.needs_fetch = true;
        }
    }

    /// Whether no revalidation of `w` has completed since it opened, or one
    /// is owed since.
    pub fn needs_fetch(&self, w: WindowKey) -> bool {
        self.windows.get(&w).is_some_and(|win| win.needs_fetch)
    }

    /// The newest known id of `w`.
    pub fn newest(&self, w: WindowKey) -> Option<MessageId> {
        self.windows.get(&w).and_then(Window::newest)
    }

    /// Merges a revalidation result: fetched rows are added or replace
    /// resident ones; resident rows inside the fetched id range that the
    /// server no longer lists are removed (deletes missed while stale);
    /// deletes seen during the fetch stay deleted. When `contiguous` is
    /// false the pages do not reach the resident rows (more was missed than
    /// one revalidation reads), so the rows up to the newest fetched id are
    /// replaced by the pages; rows newer than the pages (delivered live
    /// while the fetch ran) stay. History rows carry no
    /// `client_message_id` (REST omits it), so outbox echoes are reconciled
    /// by `chat_send_ok` and the `chat_message` broadcast alone. Emits one
    /// `WindowSnapshot` (outbox echoes included) with the new freshness.
    pub fn finish_fetch(
        &mut self,
        ticket: FetchTicket,
        pages: &[MessagePage],
        contiguous: bool,
        live: bool,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let threads = &self.threads;
        let Some(win) = self.windows.get_mut(&ticket.window) else {
            return Vec::new();
        };
        if win.fetch_gen != ticket.generation || !win.fetching {
            return Vec::new();
        }
        let before = (ticket.repeat).then(|| (win.rows.clone(), win.older, win.newer, win.stale));
        win.fetching = false;
        win.needs_fetch = false;
        // A detached window jumps to the present: its rows do not reach the
        // newest page, and history around the reader is phase 2 (4.8).
        let contiguous = contiguous && !win.detached();
        let mut held = BTreeMap::new();
        let mut held_dropped = None;
        if win.detached() {
            win.rows.clear();
            win.history = false;
            win.newer = HistoryEdge::End;
            held = std::mem::take(&mut win.held_live);
            held_dropped = win.held_dropped.take();
        }
        let fetched: Vec<&ChatMessage> = pages
            .iter()
            .flat_map(|p| p.messages.iter())
            .filter(|m| m.channel_id == ticket.window.0)
            .collect();
        let mut reread = false;
        // Unreadable messages are listed too: a row held for one stays.
        let listed: BTreeSet<MessageId> = pages.iter().flat_map(MessagePage::ids).collect();
        if let (Some(&lo), Some(&hi)) = (listed.first(), listed.last()) {
            // A gap: everything up to the newest fetched row is replaced,
            // and so are older rows when nothing vouches for them. Rows
            // above the pages stay when they arrived during the read.
            let keep_below = contiguous && !win.unseen_changes && win.coverage != Coverage::Never;
            reread = contiguous && !keep_below;
            win.rows.retain(|id, _| {
                (keep_below && *id < lo)
                    || (*id > hi && ticket.held_to.is_none_or(|held| *id > held))
                    || listed.contains(id)
            });
        } else if !contiguous {
            win.rows.clear();
        } else if pages.first().is_some_and(|p| !p.has_more) {
            // The conversation is empty: only rows that arrived during the
            // read are left.
            win.rows
                .retain(|id, _| ticket.held_to.is_none_or(|held| *id > held));
            win.older = HistoryEdge::End;
        }
        let newest_fetched = listed.last().copied();
        let from = win.fetch_edits_from;
        win.note_rechecks(from, fetched.iter().map(|m| m.id));
        for m in fetched {
            if win.deleted_during_fetch.contains(&m.id) {
                continue;
            }
            let mut row = win.with_edits_since(win.fetch_edits_from, MessageRow::from_wire(m));
            row.thread = threads.starter_link(m.id, row.thread);
            // REST rows carry no `client_message_id`: a row the live path
            // already reconciled keeps its own.
            if row.client_message_id.is_none()
                && let Some(old) = win.rows.get(&m.id)
            {
                row.client_message_id = old.client_message_id;
            }
            match win.rows.get(&m.id) {
                Some(old) if **old == row => {}
                _ => {
                    win.rows.insert(m.id, Arc::new(row));
                }
            }
        }
        if !contiguous {
            // The rows are the pages now; the newest page says what is above.
            let more = pages.first().is_none_or(|p| p.has_more);
            win.history = false;
            win.older = if more {
                HistoryEdge::More
            } else {
                HistoryEdge::End
            };
        } else if reread {
            // Nothing below the pages is kept, and such a read pages only
            // downwards: its last page says what is above the rows.
            win.older = if pages.last().is_none_or(|p| p.has_more) {
                HistoryEdge::More
            } else {
                HistoryEdge::End
            };
        } else if win.rows.len() <= pages.first().map_or(0, |p| p.messages.len())
            && pages.first().is_some_and(|p| !p.has_more)
        {
            win.older = HistoryEdge::End;
        }
        // Live rows held while detached that are newer than the pages (they
        // arrived while the read ran, the user's own send included) follow
        // them. If held rows newer than the pages were dropped, the ones
        // after them would leave a hole: they go too, and the next
        // revalidation reads them.
        let lost_above = held_dropped.is_some_and(|d| newest_fetched.is_none_or(|n| d > n));
        if !lost_above {
            for (id, r) in held {
                if newest_fetched.is_none_or(|n| id > n) && !win.deleted_during_fetch.contains(&id)
                {
                    win.rows.insert(id, r);
                }
            }
        }
        win.evict_oldest();
        win.deleted_during_fetch.clear();
        win.stale = !live;
        win.unseen_changes = !live;
        win.coverage = match newest_fetched {
            _ if live && !lost_above => Coverage::Whole,
            Some(n) => Coverage::Through(n),
            None => Coverage::Never,
        };
        let edges = win.edges(ticket.window);
        let unchanged = before.is_some_and(|(rows, older, newer, stale)| {
            (older, newer, stale) == (win.older, win.newer, win.stale) && rows == win.rows
        });
        if live && !pages.is_empty() {
            Self::note_gone(
                &mut self.read,
                ticket.window,
                win,
                ticket.heard,
                newest_fetched,
            );
        }
        let mut out = Vec::new();
        if !unchanged {
            out.extend([self.snapshot(ticket.window, rev), edges]);
        }
        out.extend(self.read_sync());
        out
    }

    /// The newest message heard of before a read that reached the end is not
    /// in it: it was deleted.
    fn note_gone(
        read: &mut ReadTracker,
        w: WindowKey,
        win: &Window,
        heard: Option<MessageId>,
        newest_fetched: Option<MessageId>,
    ) {
        if let Some(heard) = heard
            && win.newer == HistoryEdge::End
            && newest_fetched.is_none_or(|n| heard > n)
        {
            read.gone(w.0, heard);
        }
    }

    /// The window as a snapshot followed by its history edges: what a view
    /// gets when it opens a window (4.8: edges come with the first snapshot).
    pub fn snapshot_with_edges(&self, w: WindowKey, rev: Rev) -> Vec<DeltaKind> {
        let mut out = vec![self.snapshot(w, rev)];
        if let Some(win) = self.windows.get(&w) {
            out.push(win.edges(w));
        }
        out
    }

    /// Starts a history page for `dir` of `w`: `None` (and no deltas) when
    /// that end has nothing to load, a page or revalidation of the window is
    /// already running, or the window is empty. One page per window at a
    /// time, so the two ends never race over the cap.
    pub fn begin_page(
        &mut self,
        w: WindowKey,
        dir: PageDir,
    ) -> Option<(PageTicket, Vec<DeltaKind>)> {
        let win = self.windows.get_mut(&w)?;
        let busy =
            win.fetching || win.older == HistoryEdge::Loading || win.newer == HistoryEdge::Loading;
        let edge = match dir {
            PageDir::Older => win.older,
            PageDir::Newer => win.newer,
        };
        if busy || !matches!(edge, HistoryEdge::More | HistoryEdge::Failed) {
            return None;
        }
        let from = match dir {
            PageDir::Older => {
                let first = *win.rows.keys().next()?;
                win.cursor_older.map_or(first, |c| c.min(first))
            }
            PageDir::Newer => {
                let last = *win.rows.keys().next_back()?;
                win.cursor_newer.map_or(last, |c| c.max(last))
            }
        };
        match dir {
            PageDir::Older => win.older = HistoryEdge::Loading,
            PageDir::Newer => win.newer = HistoryEdge::Loading,
        }
        self.page_seq = self.page_seq.wrapping_add(1);
        win.page_gen = self.page_seq;
        win.page_edits_from = win.edit_seq;
        let ticket = PageTicket {
            window: w,
            generation: win.page_gen,
            dir,
            from,
            threads_from: self.threads.mark(),
            heard: self.read.last_message(w.0),
        };
        Some((ticket, vec![win.edges(w)]))
    }

    /// Applies a history page. A page for an older generation (a
    /// revalidation ran meanwhile) or a window that is gone is dropped.
    /// Older rows go above the first row and may push the newest rows out
    /// (the window detaches); newer rows go below the last and push the
    /// oldest out; a newer page that reaches the end reattaches the window
    /// and merges the live rows held meanwhile.
    pub fn finish_page(
        &mut self,
        ticket: PageTicket,
        page: Result<&MessagePage, ()>,
    ) -> PageOutcome {
        let w = ticket.window;
        let threads = &self.threads;
        let Some(win) = self.windows.get_mut(&w) else {
            return PageOutcome::default();
        };
        let edge = match ticket.dir {
            PageDir::Older => &mut win.older,
            PageDir::Newer => &mut win.newer,
        };
        if win.page_gen != ticket.generation || *edge != HistoryEdge::Loading {
            return PageOutcome::default();
        }
        let Ok(page) = page else {
            *edge = HistoryEdge::Failed;
            return PageOutcome {
                deltas: vec![win.edges(w)],
                revalidate: false,
            };
        };
        // Only rows past the end the page extends, new to the window and not
        // deleted meanwhile (the contract of MessagesPrepended).
        let bound = match ticket.dir {
            PageDir::Older => win.rows.keys().next().copied(),
            PageDir::Newer => win.rows.keys().next_back().copied(),
        };
        let mut fresh: Vec<Arc<MessageRow>> = page
            .messages
            .iter()
            .filter(|m| m.channel_id == w.0)
            .filter(|m| match (ticket.dir, bound) {
                (PageDir::Older, Some(b)) => m.id < b,
                (PageDir::Newer, Some(b)) => m.id > b,
                (_, None) => true,
            })
            .filter(|m| !win.recent_deletes.contains(&m.id))
            .map(|m| {
                let mut row = win.with_edits_since(win.page_edits_from, MessageRow::from_wire(m));
                row.thread = threads.starter_link(m.id, row.thread);
                Arc::new(row)
            })
            .collect();
        fresh.sort_by_key(|r| r.server_id());
        fresh.dedup_by_key(|r| r.server_id());
        match ticket.dir {
            PageDir::Older => {
                win.cursor_older = page.ids().min().or(win.cursor_older);
            }
            PageDir::Newer => {
                win.cursor_newer = page.ids().max().or(win.cursor_newer);
            }
        }
        let from = win.page_edits_from;
        win.note_rechecks(from, fresh.iter().filter_map(|r| r.server_id()));
        for r in &fresh {
            if let Some(id) = r.server_id() {
                win.rows.insert(id, Arc::clone(r));
            }
        }
        let mut deltas = Vec::new();
        let mut revalidate = false;
        match ticket.dir {
            PageDir::Older => {
                win.history = true;
                win.older = if page.has_more {
                    HistoryEdge::More
                } else {
                    HistoryEdge::End
                };
                let mut gone = Vec::new();
                while win.rows.len() > win.cap() {
                    if let Some((id, _)) = win.rows.pop_last() {
                        gone.push(MessageKey::Server(id));
                    }
                }
                if !gone.is_empty() {
                    win.cursor_newer = None;
                }
                if !gone.is_empty() && !win.detached() {
                    win.newer = HistoryEdge::More;
                    win.held_live.clear();
                    win.held_dropped = None;
                }
                if !fresh.is_empty() {
                    deltas.push(DeltaKind::MessagesPrepended {
                        window: w,
                        rows: fresh,
                    });
                }
                if !gone.is_empty() {
                    gone.reverse();
                    deltas.push(DeltaKind::MessagesUnloaded {
                        window: w,
                        keys: gone,
                    });
                }
            }
            PageDir::Newer => {
                let mut rows = fresh;
                if page.has_more {
                    win.newer = HistoryEdge::More;
                } else {
                    // Reattached: live rows held meanwhile follow the page.
                    // Held rows newer than the page that were dropped would
                    // leave a hole before the rest: all go, and a
                    // revalidation reads on from the page's last row.
                    win.newer = HistoryEdge::End;
                    win.anchor = None;
                    win.jump_owed = false;
                    let last = win.rows.keys().next_back().copied();
                    let held = std::mem::take(&mut win.held_live);
                    let dropped = win.held_dropped.take();
                    if dropped.is_some_and(|d| last.is_none_or(|l| d > l)) {
                        win.broken_above(last);
                        revalidate = true;
                    } else {
                        for (id, r) in held {
                            if last.is_none_or(|l| id > l) {
                                win.rows.insert(id, Arc::clone(&r));
                                rows.push(r);
                            }
                        }
                    }
                }
                if !page.has_more && !revalidate {
                    let last = win.rows.keys().next_back().copied();
                    Self::note_gone(&mut self.read, w, win, ticket.heard, last);
                }
                let gone = win.evict_oldest();
                if !rows.is_empty() {
                    // Unsent messages stay below what the page brings.
                    let unsent = echo_rows(&self.outbox, self.me.as_ref(), w);
                    deltas.extend(unsent.iter().map(|r| DeltaKind::MessageRemoved {
                        window: w,
                        key: r.key,
                    }));
                    rows.extend(unsent);
                    deltas.push(DeltaKind::MessagesAppended { window: w, rows });
                }
                if !gone.is_empty() {
                    deltas.push(DeltaKind::MessagesUnloaded {
                        window: w,
                        keys: gone,
                    });
                }
            }
        }
        deltas.push(win.edges(w));
        // A window back on the live tail reads on.
        deltas.extend(self.read_sync());
        PageOutcome { deltas, revalidate }
    }

    /// The reader is at the live edge: a window that grew with older pages
    /// trims back to [`RESIDENT_ROWS`] from the top. Nothing while detached
    /// or while a page is in flight.
    pub fn release_history(&mut self, w: WindowKey) -> Vec<DeltaKind> {
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if !win.history || win.detached() || win.older == HistoryEdge::Loading {
            return Vec::new();
        }
        win.history = false;
        let was = win.older;
        let keys = win.evict_oldest();
        let mut out = Vec::new();
        if !keys.is_empty() {
            out.push(DeltaKind::MessagesUnloaded { window: w, keys });
        }
        if win.older != was {
            out.push(win.edges(w));
        }
        out
    }

    /// The fetch failed: the window stays as it is (stale when not live).
    /// While `online`, a window without rows says so at its older end, where
    /// the reader can ask again; offline, the reconnect reads it.
    pub fn fail_fetch(&mut self, ticket: FetchTicket, online: bool) -> Option<DeltaKind> {
        let win = self
            .windows
            .get_mut(&ticket.window)
            .filter(|win| win.fetch_gen == ticket.generation)?;
        win.fetching = false;
        if !online || !win.rows.is_empty() {
            return None;
        }
        win.older = HistoryEdge::Failed;
        Some(win.edges(ticket.window))
    }

    /// Whether `w` holds nothing because its first read failed.
    pub fn first_read_failed(&self, w: WindowKey) -> bool {
        self.windows
            .get(&w)
            .is_some_and(|win| win.rows.is_empty() && win.older == HistoryEdge::Failed)
    }

    /// The whole window as a snapshot delta, outbox echoes last.
    pub fn snapshot(&self, w: WindowKey, rev: Rev) -> DeltaKind {
        let mut rows: Vec<Arc<MessageRow>> = Vec::new();
        let mut stale = true;
        if let Some(win) = self.windows.get(&w) {
            rows.extend(win.rows.values().cloned());
            stale = win.stale;
        }
        rows.extend(echo_rows(&self.outbox, self.me.as_ref(), w));
        DeltaKind::WindowSnapshot {
            window: w,
            rev,
            rows: rows.into(),
            stale,
        }
    }

    // ----- messages -------------------------------------------------------

    /// Places a delivered live row, keeping the cap: into the rows, or held
    /// while the window is detached from the live tail.
    fn insert_row(win: &mut Window, w: WindowKey, row: Arc<MessageRow>, id: MessageId) -> Placed {
        if win.detached() {
            win.held_live.insert(id, row);
            while win.held_live.len() > HELD_LIVE_ROWS {
                if let Some((gone, _)) = win.held_live.pop_first() {
                    win.held_dropped = win.held_dropped.max(Some(gone));
                }
            }
            return Placed::Held;
        }
        // Below rows whose older history is not loaded: the next page would
        // start under it and leave out everything between.
        if win.older != HistoryEdge::End && win.rows.keys().next().is_some_and(|first| id < *first)
        {
            return Placed::Unread;
        }
        let at_end = win.rows.keys().next_back().is_none_or(|last| *last < id);
        win.rows.insert(id, row);
        let was = win.older;
        let keys = win.evict_oldest();
        let mut unloaded = Vec::new();
        if !keys.is_empty() {
            unloaded.push(DeltaKind::MessagesUnloaded { window: w, keys });
        }
        if win.older != was {
            unloaded.push(win.edges(w));
        }
        Placed::Rows { at_end, unloaded }
    }

    /// `chat_message`: the author stops typing there, and the row goes to
    /// its window. A message the window already holds (a replay) is older
    /// than any typing shown now, so it leaves typing alone.
    pub fn apply_chat_message(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        self.chat_message(m, rev, false)
    }

    /// [`Self::apply_chat_message`] for a resume's replayed frame, whose
    /// `mention_count` is not replayed: its mention counts here.
    pub fn apply_replayed_message(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        let mention = self.mentions_viewer(m);
        self.chat_message(m, rev, mention)
    }

    /// Whether `m` names the viewer, a role of theirs or everyone. `@here`
    /// is left out: it only reaches who was online when it was sent.
    fn mentions_viewer(&self, m: &ChatMessage) -> bool {
        let Some(me) = self.me.as_ref().map(|me| me.id) else {
            return false;
        };
        let roles = self.members.get(me).map(|row| &*row.role_ids);
        !self.is_blocked(m.user.id)
            && (m.mentions.contains(&me)
                || (m.mention_roles.iter()).any(|r| roles.is_some_and(|mine| mine.contains(r)))
                || (m.mentions_everyone && !m.mentions_here))
    }

    fn chat_message(&mut self, m: &ChatMessage, rev: Rev, mention: bool) -> Vec<DeltaKind> {
        let replay = self
            .windows
            .get(&WindowKey(m.channel_id))
            .is_some_and(|w| w.rows.contains_key(&m.id));
        let mut out = if replay {
            Vec::new()
        } else {
            self.typing.stopped(m.channel_id, m.user.id)
        };
        out.extend(self.chat_message_rows(m, rev));
        let me = self.me.as_ref().map(|me| me.id);
        out.extend(self.read.message(m, me, mention));
        out.extend(self.read_sync());
        if self.dms.message(m) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    fn chat_message_rows(&mut self, m: &ChatMessage, rev: Rev) -> Vec<DeltaKind> {
        let w = WindowKey(m.channel_id);
        let mine = self.me.as_ref().is_some_and(|me| me.id == m.user.id);
        let Some(win) = self.windows.get_mut(&w) else {
            if mine {
                let _ = self.outbox.acknowledge(m.client_message_id, None, m.id);
            }
            return Vec::new();
        };
        let mut row = MessageRow::from_wire(m);
        win.keep_newer_poll(m.id, &mut row);
        let row = Arc::new(row);
        let known = win.rows.get(&m.id).cloned();
        // The echo is reconciled whether or not history already brought the
        // row in.
        let ack = if mine {
            self.outbox.acknowledge(m.client_message_id, None, m.id)
        } else {
            Ack::Unknown
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        if let Some(existing) = known {
            let unchanged = *existing == *row;
            let row = if unchanged {
                existing
            } else {
                win.rows.insert(m.id, Arc::clone(&row));
                row
            };
            return match ack {
                Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                    window: w,
                    local,
                    row,
                }],
                Ack::AlreadyAcked | Ack::Unknown if unchanged => Vec::new(),
                Ack::AlreadyAcked | Ack::Unknown => {
                    vec![DeltaKind::MessageReplaced { window: w, row }]
                }
            };
        }
        let unloaded = match Self::insert_row(win, w, Arc::clone(&row), m.id) {
            Placed::Held | Placed::Unread => {
                // The row is not on screen; its echo goes.
                return match ack {
                    Ack::Reconciled { local, .. } => vec![DeltaKind::MessageRemoved {
                        window: w,
                        key: MessageKey::Local(local),
                    }],
                    Ack::AlreadyAcked | Ack::Unknown => Vec::new(),
                };
            }
            Placed::Rows { at_end: false, .. } => return vec![self.snapshot(w, rev)],
            Placed::Rows { unloaded, .. } => unloaded,
        };
        let mut out: Vec<DeltaKind> = match ack {
            Ack::Reconciled { local, .. } => vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row,
            }],
            Ack::AlreadyAcked | Ack::Unknown => vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }],
        };
        out.extend(unloaded);
        out
    }

    /// `chat_send_ok`, matched by `client_message_id` or envelope id.
    pub fn apply_chat_send_ok(
        &mut self,
        ok: &ChatSendOk,
        request: Option<RequestId>,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let Ack::Reconciled {
            local,
            channel,
            content,
            rich,
            reply,
            files,
            sticker,
        } = self
            .outbox
            .acknowledge(ok.client_message_id, request, ok.message_id)
        else {
            return Vec::new();
        };
        let w = WindowKey(channel);
        let Some(me) = self.me.clone() else {
            return Vec::new();
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        // History may already hold the row: merge by message id.
        if let Some(existing) = win.rows.get(&ok.message_id) {
            return vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row: Arc::clone(existing),
            }];
        }
        let row = Arc::new(MessageRow {
            key: MessageKey::Server(ok.message_id),
            channel,
            author: me.id,
            author_name: me.name,
            byline: Byline::Member,
            author_avatar: None,
            kind: None,
            content,
            rich,
            timestamp: Arc::from(ok.timestamp.0.as_str()),
            edited_at: None,
            attachments: files
                .iter()
                .filter(|f| !ok.skipped_attachment_ids.contains(&f.id))
                .cloned()
                .collect(),
            link_cards: Default::default(),
            client_message_id: Some(local),
            mentions: Default::default(),
            reply: reply.map(|id| ReplyRef::to(id, win.rows.get(&id).map(|r| &**r))),
            reactions: Arc::default(),
            pinned: false,
            thread: None,
            group_event: None,
            call: None,
            sticker,
            poll: None,
            forward: None,
            state: RowState::Delivered,
        });
        let unloaded = match Self::insert_row(win, w, Arc::clone(&row), ok.message_id) {
            Placed::Rows { at_end: false, .. } => return vec![self.snapshot(w, rev)],
            Placed::Rows { unloaded, .. } => unloaded,
            // The row is not on screen; its echo goes.
            Placed::Held | Placed::Unread => {
                return vec![DeltaKind::MessageRemoved {
                    window: w,
                    key: MessageKey::Local(local),
                }];
            }
        };
        let mut out = vec![DeltaKind::EchoReconciled {
            window: w,
            local,
            row,
        }];
        out.extend(unloaded);
        out
    }

    /// `chat_edited`.
    pub fn apply_chat_edited(&mut self, e: &ChatEdited) -> Vec<DeltaKind> {
        let mut out = self.chat_edited_rows(e);
        if self.dms.edited(e) {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    fn chat_edited_rows(&mut self, e: &ChatEdited) -> Vec<DeltaKind> {
        let w = WindowKey(e.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        let pins_stale = win.maybe_pinned(e.message_id);
        win.remember(RecentChange::Edit(Arc::new(e.clone())));
        if let Some(held) = win.held_live.get_mut(&e.message_id) {
            let mut row = (**held).clone();
            edit_row(&mut row, e);
            *held = Arc::new(row);
        }
        let mut out = Vec::new();
        if let Some(old) = win.rows.get(&e.message_id) {
            let mut row = (**old).clone();
            edit_row(&mut row, e);
            if row != **old {
                let row = Arc::new(row);
                win.rows.insert(e.message_id, Arc::clone(&row));
                out.push(DeltaKind::MessageReplaced { window: w, row });
            }
        }
        // Replies to it show the new text.
        out.extend(win.refresh_replies_to(w, e.message_id, &e.content));
        if pins_stale {
            out.push(DeltaKind::PinsChanged {
                channel: e.channel_id,
            });
        }
        out
    }

    /// `message_link_previews`: replaces a loaded or held row's cards unless
    /// it holds cards for a newer text; a frame for a message not loaded is
    /// only remembered for a page read already running.
    pub fn apply_message_link_previews(&mut self, f: &MessageLinkPreviews) -> Vec<DeltaKind> {
        let w = WindowKey(f.channel_id);
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        win.remember(RecentChange::Cards(Arc::new(f.clone())));
        if let Some(held) = win.held_live.get_mut(&f.message_id) {
            let mut row = (**held).clone();
            if row
                .link_cards
                .offer(&f.content_version, &f.link_previews)
                .stored()
            {
                *held = Arc::new(row);
            }
        }
        let Some(old) = win.rows.get(&f.message_id) else {
            return Vec::new();
        };
        let mut row = (**old).clone();
        // A version-only change is stored without a redraw, so a late frame
        // built for an older version cannot bring old cards back.
        let offer = row.link_cards.offer(&f.content_version, &f.link_previews);
        if !offer.stored() {
            return Vec::new();
        }
        let row = Arc::new(row);
        win.rows.insert(f.message_id, Arc::clone(&row));
        if offer == CardOffer::Changed {
            vec![DeltaKind::MessageReplaced { window: w, row }]
        } else {
            Vec::new()
        }
    }

    /// `chat_deleted`.
    pub fn apply_chat_deleted(&mut self, d: &ChatDeleted) -> Vec<DeltaKind> {
        let w = WindowKey(d.channel_id);
        let mut out = Vec::new();
        self.read.gone(d.channel_id, d.message_id);
        out.extend(self.read.mention_deleted(d.channel_id, d.message_id));
        if self.dms.deleted(d.channel_id, d.message_id) {
            self.dm_list_stale = true;
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        let Some(win) = self.windows.get_mut(&w) else {
            return out;
        };
        if win.fetching && win.deleted_during_fetch.len() < MAX_DELETES_DURING_FETCH {
            win.deleted_during_fetch.push_back(d.message_id);
        }
        let pins_stale = win.maybe_pinned(d.message_id);
        win.remember_delete(d.message_id);
        win.held_live.remove(&d.message_id);
        if win.rows.remove(&d.message_id).is_some() {
            out.push(DeltaKind::MessageRemoved {
                window: w,
                key: MessageKey::Server(d.message_id),
            });
        }
        // Replies to it now say the original was deleted.
        out.extend(win.redact_replies_to(w, d.message_id));
        if pins_stale {
            out.push(DeltaKind::PinsChanged {
                channel: d.channel_id,
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// A user send: the echo row is appended to its window, if open.
    pub fn echo_appended(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, true)
    }

    /// An echo's state changed (failed, retried).
    pub fn echo_changed(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, false)
    }

    fn echo_delta(
        &self,
        id: ClientMessageId,
        channel: ChannelId,
        appended: bool,
    ) -> Vec<DeltaKind> {
        let w = WindowKey(channel);
        let (Some(me), true) = (&self.me, self.windows.contains_key(&w)) else {
            return Vec::new();
        };
        let Some(row) = self.outbox.echo_row(id, me.id, &me.name) else {
            return Vec::new();
        };
        let row = Arc::new(row);
        if appended {
            vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }]
        } else {
            vec![DeltaKind::MessageReplaced { window: w, row }]
        }
    }

    /// The server took a message of the viewer since the last call: slow
    /// mode counts from `now` where it holds the viewer back. `counted` is
    /// false for one it had already stored.
    pub fn accepted_send(&mut self, counted: bool, now: Instant) -> Vec<DeltaKind> {
        match self.outbox.take_accepted() {
            Some(channel) if counted => self.start_slow_mode(channel, now),
            _ => Vec::new(),
        }
    }

    /// Slow mode holds the viewer back in `channel` from `now`.
    pub fn start_slow_mode(&self, channel: ChannelId, now: Instant) -> Vec<DeltaKind> {
        self.channel_row(channel)
            .and_then(ChannelRow::slow_mode)
            .map(|_| DeltaKind::SlowModeStarted {
                channel,
                at: now.into_std(),
            })
            .into_iter()
            .collect()
    }

    /// An `error` answered an outbox send: the echo fails.
    pub fn refuse_send(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) -> Option<(ClientMessageId, ChannelId)> {
        let id = self.outbox.refuse(request, code)?;
        let channel = self.outbox_channel(id)?;
        Some((id, channel))
    }

    /// The channel as the server lists it; `None` for a DM, a thread or a
    /// channel the viewer does not see.
    pub fn channel_row(&self, channel: ChannelId) -> Option<&ChannelRow> {
        self.channels.get(&channel).map(|c| &**c)
    }

    /// The next outbox entry to write and when its turn is: slow mode
    /// spaces the messages queued for a channel that holds the viewer to it.
    pub fn outbox_due(
        &self,
        now: tokio::time::Instant,
    ) -> Option<(tokio::time::Instant, ClientMessageId)> {
        self.outbox.next_due(now, |channel| {
            let secs = self
                .channel_row(channel)
                .filter(|c| c.can_bypass_slow_mode != Some(true))
                .map_or(0, |c| c.slow_mode);
            std::time::Duration::from_secs(u64::from(secs))
        })
    }

    /// The channel of an outbox entry.
    pub fn outbox_channel(&self, id: ClientMessageId) -> Option<ChannelId> {
        let me = self.me.as_ref()?;
        self.outbox.echo_row(id, me.id, &me.name).map(|r| r.channel)
    }
}

mod jump;

pub use jump::{AroundOutcome, JumpStart};

#[cfg(test)]
mod dm_tests;
#[cfg(test)]
mod gap_tests;
#[cfg(test)]
mod paging_tests;

#[cfg(test)]
mod link_card_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::payloads::Timestamp;

    fn msg(id: i64, ch: i64, user: i64, text: &str, cmid: Option<ClientMessageId>) -> ChatMessage {
        let mut v: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": id, "channel_id": ch,
            "user": {"id": user, "username": format!("u{user}")},
            "content": text, "timestamp": "2026-12-16T00:00:00Z"
        }))
        .unwrap();
        v.client_message_id = cmid;
        v
    }

    fn state() -> DomainState {
        let mut s = DomainState::new();
        s.set_me(Me {
            id: UserId::new(1).unwrap(),
            name: Arc::from("me"),
        });
        s.open_window(WindowKey(ChannelId::new(5).unwrap()), false);
        s
    }

    #[test]
    fn duplicate_chat_message_is_ignored_and_edits_replace() {
        let mut s = state();
        let m = msg(10, 5, 2, "a", None);
        assert_eq!(s.apply_chat_message(&m, Rev(1)).len(), 1);
        assert!(s.apply_chat_message(&m, Rev(2)).is_empty());
        let e: ChatEdited = serde_json::from_value(serde_json::json!({
            "message_id": 10, "channel_id": 5, "content": "b", "edited_at": "t"
        }))
        .unwrap();
        assert!(matches!(
            s.apply_chat_edited(&e).as_slice(),
            [DeltaKind::MessageReplaced { .. }]
        ));
    }

    #[test]
    fn the_end_of_a_call_reaches_its_row_without_an_edited_mark() {
        let mut s = state();
        let row: ChatMessage = serde_json::from_value(serde_json::json!({
            "id": 10, "channel_id": 5, "user": {"id": 2, "username": "u2"},
            "content": "started a call.", "timestamp": "t", "kind": "call",
            "call": {"started_at": "a", "ended_at": null, "participants": [2]}
        }))
        .unwrap();
        s.apply_chat_message(&row, Rev(1));
        let end: ChatEdited = serde_json::from_value(serde_json::json!({
            "message_id": 10, "channel_id": 5, "content": "x", "edited_at": null,
            "kind": "call", "mentions": [],
            "call": {"started_at": "a", "ended_at": "b", "participants": [2, 1]}
        }))
        .unwrap();
        s.apply_chat_edited(&end);
        let win = s.window(WindowKey(ChannelId::new(5).unwrap())).unwrap();
        let row = win.rows().next().unwrap();
        let call = row.call.as_ref().unwrap();
        assert_eq!(call.ended_at.as_ref().map(|t| t.0.as_str()), Some("b"));
        assert_eq!(call.participants.len(), 2);
        assert_eq!(row.edited_at, None);
    }

    #[test]
    fn an_edit_replaces_every_mention_the_message_had() {
        let mut s = state();
        s.apply_chat_message(&msg(10, 5, 2, "a", None), Rev(1));
        let edit = |body: serde_json::Value| -> ChatEdited {
            let mut e = serde_json::json!({"message_id": 10, "channel_id": 5, "content": "b"});
            for (k, v) in body.as_object().unwrap() {
                e[k] = v.clone();
            }
            serde_json::from_value(e).unwrap()
        };
        let mentions = |d: &[DeltaKind]| match d {
            [DeltaKind::MessageReplaced { row, .. }] => row.mentions.clone(),
            other => panic!("{other:?}"),
        };
        let d = s.apply_chat_edited(&edit(serde_json::json!({
            "mentions": [3], "mention_roles": [4],
            "mentions_everyone": true, "mentions_here": true
        })));
        let m = mentions(&d);
        assert!(m.everyone && m.here);
        assert_eq!((m.users.len(), m.roles.len()), (1, 1));
        // The next edit takes them all out again.
        let d = s.apply_chat_edited(&edit(serde_json::json!({
            "mentions": [], "mention_roles": [],
            "mentions_everyone": false, "mentions_here": false
        })));
        assert_eq!(mentions(&d), Mentions::default());
    }

    #[test]
    fn send_ok_then_broadcast_reconciles_once() {
        let mut s = state();
        let ch = ChannelId::new(5).unwrap();
        let id = s
            .outbox_mut()
            .enqueue(ch, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let req = RequestId::from_random_bytes([1; 16]);
        s.outbox_mut()
            .frame_for(id, req, tokio::time::Instant::now());
        let ok = ChatSendOk {
            message_id: MessageId::new(20).unwrap(),
            timestamp: Timestamp("t".into()),
            client_message_id: Some(id),
            deduplicated: false,
            skipped_attachment_ids: Vec::new(),
        };
        assert!(matches!(
            s.apply_chat_send_ok(&ok, Some(req), Rev(1)).as_slice(),
            [DeltaKind::EchoReconciled { .. }]
        ));
        // The broadcast of the same message changes nothing visible but the
        // timestamp text; the deduplicated retry ack is a no-op.
        let m = msg(20, 5, 1, "hello", Some(id));
        let d = s.apply_chat_message(&m, Rev(2));
        assert!(
            d.iter()
                .all(|k| matches!(k, DeltaKind::MessageReplaced { .. }))
        );
        assert!(s.apply_chat_send_ok(&ok, Some(req), Rev(3)).is_empty());
        assert_eq!(s.window(WindowKey(ch)).unwrap().rows().count(), 1);
    }

    /// Slow mode counts from the first word that the server took the
    /// message, once; a send it already had, and a viewer it does not hold
    /// back, start nothing.
    #[test]
    fn slow_mode_starts_once_per_accepted_send() {
        let ch = ChannelId::new(5).unwrap();
        let now = Instant::now();
        let started = [DeltaKind::SlowModeStarted {
            channel: ch,
            at: now.into_std(),
        }];
        let with = |slow: i64, bypass: bool| {
            let mut s = state();
            let c: ReadyChannel = serde_json::from_value(serde_json::json!({
                "id": 5, "name": "c", "type": "text", "position": 0,
                "slow_mode": slow, "can_bypass_slow_mode": bypass
            }))
            .unwrap();
            s.channels.insert(ch, Arc::new(ChannelRow::from_wire(&c)));
            let id = s
                .outbox_mut()
                .enqueue(ch, "hello", 1_800_000_000_000, [7; 16])
                .unwrap();
            (s, msg(20, 5, 1, "hello", Some(id)))
        };
        let (mut s, m) = with(10, false);
        s.apply_chat_message(&m, Rev(1));
        assert_eq!(s.accepted_send(true, now), started);
        s.apply_chat_message(&m, Rev(2));
        assert!(s.accepted_send(true, now).is_empty());

        let (mut s, m) = with(10, false);
        s.apply_chat_message(&m, Rev(1));
        assert!(s.accepted_send(false, now).is_empty());
        assert!(s.accepted_send(true, now).is_empty(), "forgotten");

        for (slow, bypass) in [(10, true), (0, false)] {
            let (mut s, m) = with(slow, bypass);
            s.apply_chat_message(&m, Rev(1));
            assert!(s.accepted_send(true, now).is_empty());
        }
    }

    #[test]
    fn a_reply_acked_before_its_broadcast_keeps_its_parent() {
        let mut s = state();
        let ch = ChannelId::new(5).unwrap();
        s.apply_chat_message(&msg(10, 5, 2, "the parent", None), Rev(1));
        let parent = MessageId::new(10).unwrap();
        let to = crate::outbox::ReplyTo {
            id: parent,
            ping: false,
        };
        let id = s
            .outbox_mut()
            .enqueue_reply(ch, "yes", Some(to), 1_800_000_000_000, [7; 16])
            .unwrap();
        let req = RequestId::from_random_bytes([1; 16]);
        s.outbox_mut()
            .frame_for(id, req, tokio::time::Instant::now());
        let ok = ChatSendOk {
            message_id: MessageId::new(20).unwrap(),
            timestamp: Timestamp("t".into()),
            client_message_id: Some(id),
            deduplicated: true,
            skipped_attachment_ids: Vec::new(),
        };
        let d = s.apply_chat_send_ok(&ok, Some(req), Rev(2));
        let [DeltaKind::EchoReconciled { row, .. }] = d.as_slice() else {
            panic!("{d:?}");
        };
        let reply = row.reply.as_ref().expect("reply kept");
        assert_eq!(reply.id, parent);
        assert!(matches!(
            &reply.snippet,
            Some(crate::rows::ReplySnippet::Live { text, .. }) if text.text() == "the parent"
        ));
    }

    #[test]
    fn fetch_removes_rows_deleted_while_stale_and_keeps_deletes_seen_during_fetch() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        for id in [1, 2, 3] {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let ticket = s.begin_fetch(w).unwrap();
        // Deleted live while the fetch was in flight.
        s.apply_chat_deleted(&ChatDeleted {
            message_id: MessageId::new(3).unwrap(),
            channel_id: w.0,
        });
        // The page (fetched before the delete) lists 1 and 3 and a new 4;
        // 2 was deleted while the window was stale.
        let page = MessagePage {
            messages: vec![
                msg(1, 5, 2, "x", None),
                msg(3, 5, 2, "x", None),
                msg(4, 5, 2, "x", None),
            ]
            .into(),
            has_more: false,
        };
        let d = s.finish_fetch(ticket, &[page], true, true, Rev(5));
        let DeltaKind::WindowSnapshot { rows, stale, .. } = &d[0] else {
            panic!("expected a snapshot");
        };
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.server_id())
            .map(MessageId::get)
            .collect();
        assert_eq!(ids, vec![1, 4]);
        assert!(!stale);
        // A result for an old generation is dropped.
        assert!(s.finish_fetch(ticket, &[], true, true, Rev(6)).is_empty());
    }

    #[test]
    fn a_second_read_says_nothing_unless_it_brings_something() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        s.open_window(w, false);
        let page = |ids: &[i64]| MessagePage {
            messages: ids
                .iter()
                .map(|i| msg(*i, 5, 2, "x", None))
                .collect::<Vec<_>>()
                .into(),
            has_more: false,
        };
        let read = |s: &mut DomainState, ids: &[i64], repeat: bool| {
            let mut ticket = s.begin_fetch(w).unwrap();
            ticket.repeat = repeat;
            s.finish_fetch(ticket, &[page(ids)], true, true, Rev(2))
                .iter()
                .any(|d| matches!(d, DeltaKind::WindowSnapshot { .. }))
        };
        assert!(read(&mut s, &[1], false));
        assert!(!read(&mut s, &[1], true));
        assert!(read(&mut s, &[1, 2], true));
    }

    #[test]
    fn a_fetch_from_before_a_thread_change_keeps_the_live_link() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        let thread: owncord_proto::payloads::ThreadInfo =
            serde_json::from_value(serde_json::json!({
                "id": 91, "parent_id": 5, "name": "t", "owner_id": 2,
                "starter_message_id": 1, "archived": false, "locked": false,
                "auto_archive_minutes": 1440, "message_count": 0,
                "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
            }))
            .unwrap();
        let mut started = msg(1, 5, 2, "x", None);
        started.thread = Some(thread.clone());
        s.apply_chat_message(&msg(1, 5, 2, "x", None), Rev(1));
        s.apply_chat_message(&msg(2, 5, 2, "y", None), Rev(1));
        let link = |s: &DomainState, id: i64| {
            s.window(w)
                .unwrap()
                .rows()
                .find(|r| r.server_id() == MessageId::new(id))
                .and_then(|r| r.thread)
        };

        // The page was read before the thread was made: the row links.
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_thread_created(&thread);
        let page = MessagePage {
            messages: vec![msg(1, 5, 2, "x", None), msg(2, 5, 2, "y", None)].into(),
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(2));
        assert_eq!(link(&s, 1), ChannelId::new(91));

        // The page was read before the thread was deleted: no link comes back.
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_thread_deleted(&owncord_proto::payloads::ThreadDeleted {
            channel_id: w.0,
            thread_id: ChannelId::new(91).unwrap(),
        });
        let page = MessagePage {
            messages: vec![started, msg(2, 5, 2, "y", None)].into(),
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(3));
        assert_eq!(link(&s, 1), None);
        assert!(s.threads().get(ChannelId::new(91).unwrap()).is_none());
    }

    #[test]
    fn a_thread_its_starter_no_longer_carries_is_forgotten() {
        let mut s = state();
        let thread = serde_json::from_value(serde_json::json!({
            "id": 91, "parent_id": 5, "name": "t", "owner_id": 1,
            "starter_message_id": 1, "archived": false, "locked": false,
            "auto_archive_minutes": 1440, "message_count": 0,
            "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
        }))
        .unwrap();
        let before = s.threads().mark();
        s.apply_thread_created(&thread);
        // A page read before the thread was made knows nothing about it.
        s.forget_threads(&[msg(1, 5, 2, "x", None)], before);
        assert!(s.threads().get(ChannelId::new(91).unwrap()).is_some());
        let after = s.threads().mark();
        s.forget_threads(&[msg(1, 5, 2, "x", None)], after);
        assert!(s.threads().get(ChannelId::new(91).unwrap()).is_none());
    }

    fn echo_rows(s: &DomainState, w: WindowKey) -> Vec<MessageKey> {
        let DeltaKind::WindowSnapshot { rows, .. } = s.snapshot(w, Rev(99)) else {
            panic!("expected a snapshot");
        };
        rows.iter().map(|r| r.key).collect()
    }

    /// History brings the user's row in before its broadcast: the broadcast
    /// still reconciles the echo, so the window shows one delivered row.
    #[test]
    fn a_broadcast_for_a_fetched_row_still_reconciles_the_echo() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        let id = s
            .outbox_mut()
            .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let req = RequestId::from_random_bytes([1; 16]);
        s.outbox_mut()
            .frame_for(id, req, tokio::time::Instant::now());
        // History does not carry client_message_id.
        let ticket = s.begin_fetch(w).unwrap();
        let page = MessagePage {
            messages: vec![msg(20, 5, 1, "hello", None)].into(),
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(2));
        let d = s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(3));
        assert!(
            matches!(d.as_slice(), [DeltaKind::EchoReconciled { local, .. }] if *local == id),
            "{d:?}"
        );
        assert!(s.outbox().is_empty());
        let mid = MessageId::new(20).unwrap();
        assert_eq!(echo_rows(&s, w), vec![MessageKey::Server(mid)]);
    }

    /// A revalidation that lands after the live row keeps the row's
    /// `client_message_id`, which REST rows do not carry.
    #[test]
    fn a_fetch_after_the_live_row_keeps_its_client_message_id() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        let id = s
            .outbox_mut()
            .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(2));
        let page = MessagePage {
            messages: vec![msg(20, 5, 1, "hello", None)].into(),
            has_more: false,
        };
        s.finish_fetch(ticket, &[page], true, true, Rev(3));
        let row = s.window(w).unwrap().rows().next().unwrap().clone();
        assert_eq!(row.client_message_id, Some(id));
    }

    /// Pages that do not reach the resident rows replace the window up to
    /// the newest fetched row; a row delivered live during the fetch stays.
    #[test]
    fn a_fetch_that_leaves_a_gap_replaces_the_window() {
        let mut s = state();
        let w = WindowKey(ChannelId::new(5).unwrap());
        for id in [1, 2, 3] {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let ticket = s.begin_fetch(w).unwrap();
        s.apply_chat_message(&msg(950, 5, 2, "live", None), Rev(1));
        let page = MessagePage {
            messages: vec![msg(900, 5, 2, "x", None), msg(901, 5, 2, "x", None)].into(),
            has_more: true,
        };
        s.finish_fetch(ticket, &[page], false, true, Rev(2));
        let ids: Vec<i64> = s
            .window(w)
            .unwrap()
            .rows()
            .filter_map(|r| r.server_id())
            .map(MessageId::get)
            .collect();
        assert_eq!(ids, vec![900, 901, 950]);
    }

    #[test]
    fn a_channel_created_while_connected_counts_and_is_read() {
        let mut s = state();
        let new: owncord_proto::payloads::ReadyChannel = serde_json::from_value(
            serde_json::json!({"id": 9, "name": "new", "type": "text", "position": 0}),
        )
        .unwrap();
        let c = ChannelId::new(9).unwrap();
        s.apply_channel_upsert(&new);
        assert_eq!(s.unread(c), Some(UnreadRow::default()));
        s.apply_chat_message(&msg(4, 9, 2, "x", None), Rev(1));
        assert_eq!(s.unread(c).map(|u| u.unread), Some(1));
        // An update later keeps the counters.
        s.apply_channel_upsert(&new);
        assert_eq!(s.unread(c).map(|u| u.unread), Some(1));
    }

    #[test]
    fn resident_cap_evicts_oldest() {
        let mut s = state();
        for id in 1..=i64::try_from(RESIDENT_ROWS).unwrap() + 3 {
            s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
        }
        let w = WindowKey(ChannelId::new(5).unwrap());
        assert_eq!(s.window(w).unwrap().rows().count(), RESIDENT_ROWS);
    }

    /// A server without channels says so, or its list would seem to be on
    /// its way for ever.
    #[test]
    fn a_ready_without_channels_tells_the_empty_tree() {
        let out = state().apply_ready(&[], Capabilities::default(), &[], None);
        let told = out.iter().any(
            |d| matches!(d, DeltaKind::ChannelTreeChanged { channels } if channels.is_empty()),
        );
        assert!(told, "{out:?}");
    }

    #[test]
    fn ready_orders_channels_members_roles_timeouts_and_clears_typing() {
        use owncord_proto::payloads::{WireMember, WireRole, WireTimeout};
        let mut s = state();
        let t0 = Instant::now();
        s.apply_typing(ChannelId::new(5).unwrap(), UserId::new(2).unwrap(), t0);
        let channels: Vec<ReadyChannel> = serde_json::from_value(serde_json::json!([
            {"id": 5, "name": "general", "type": "text", "position": 0}
        ]))
        .unwrap();
        let members: Vec<WireMember> = serde_json::from_value(serde_json::json!([
            {"id": 2, "username": "b", "status": "online"}
        ]))
        .unwrap();
        let roles: Vec<WireRole> =
            serde_json::from_value(serde_json::json!([{"id": 4, "name": "Member"}])).unwrap();
        let timeouts: Vec<WireTimeout> = serde_json::from_value(serde_json::json!([
            {"user_id": 2, "expires_at": "2026-12-17T00:00:00Z"}
        ]))
        .unwrap();
        let d = s.apply_ready_with_members(
            &channels,
            Capabilities::default(),
            &[],
            None,
            Some(ReadyMembers {
                members: &members,
                roles: &roles,
                timeouts: Some(&timeouts),
                activities: None,
                listening: None,
            }),
        );
        let kinds: Vec<&str> = d
            .iter()
            .map(|k| match k {
                DeltaKind::ChannelTreeChanged { .. } => "tree",
                DeltaKind::TypingChanged { .. } => "typing",
                DeltaKind::MembersSnapshot { .. } => "members",
                DeltaKind::RolesChanged { .. } => "roles",
                DeltaKind::TimeoutsChanged { .. } => "timeouts",
                _ => "other",
            })
            .collect();
        assert_eq!(kinds, ["tree", "typing", "members", "roles", "timeouts"]);
        assert_eq!(s.next_typing_expiry(), None);
    }

    #[test]
    fn a_message_ends_its_author_typing_and_own_typing_is_ignored() {
        let mut s = state();
        let t0 = Instant::now();
        let c = ChannelId::new(5).unwrap();
        assert!(
            s.apply_typing(c, UserId::new(1).unwrap(), t0).is_empty(),
            "me"
        );
        assert_eq!(s.apply_typing(c, UserId::new(2).unwrap(), t0).len(), 1);
        let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
        assert!(matches!(
            d.as_slice(),
            [DeltaKind::TypingChanged { users, .. }, DeltaKind::MessagesAppended { .. }]
                if users.is_empty()
        ));
    }

    #[test]
    fn a_replayed_message_leaves_typing_and_a_channel_delete_clears_it() {
        let mut s = state();
        let t0 = Instant::now();
        let c = ChannelId::new(5).unwrap();
        s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
        s.apply_typing(c, UserId::new(2).unwrap(), t0);
        let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(2));
        assert!(
            !d.iter()
                .any(|k| matches!(k, DeltaKind::TypingChanged { .. })),
            "{d:?}"
        );
        // A channel this state never listed still tells the view its
        // typing set is gone.
        let other = ChannelId::new(77).unwrap();
        s.apply_typing(other, UserId::new(3).unwrap(), t0);
        assert!(matches!(
            s.apply_channel_delete(other).as_slice(),
            [DeltaKind::TypingChanged { users, .. }] if users.is_empty()
        ));
        assert!(s.apply_channel_delete(other).is_empty());
    }

    #[test]
    fn a_self_rename_reaches_echoes_without_a_member_row() {
        let mut s = state();
        let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
            "user_id": 1, "username": "me2", "display_name": "Nick"
        }))
        .unwrap();
        assert!(s.apply_user_update(&u).is_empty(), "no member row");
        assert_eq!(&*s.me().unwrap().name, "Nick");
        let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
            "user_id": 1, "username": "me2", "display_name": null
        }))
        .unwrap();
        s.apply_user_update(&u);
        assert_eq!(&*s.me().unwrap().name, "me2");
    }

    fn voice_row(user: i64, channel: i64, muted: bool) -> VoiceStateRow {
        VoiceStateRow {
            channel_id: ChannelId::new(channel).unwrap(),
            user_id: UserId::new(user).unwrap(),
            muted,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: false,
            screenshare: false,
        }
    }

    fn roster_of(kind: &DeltaKind) -> Vec<VoiceStateRow> {
        let DeltaKind::VoiceRosterChanged { roster, .. } = kind else {
            panic!("{kind:?}")
        };
        roster.to_vec()
    }

    /// Only the last roster of a batch is looked at: one who came and left
    /// within it still shows in the count of the channel.
    #[test]
    fn a_join_counts_for_its_channel() {
        let (here, other) = (10, 11);
        let joins = |s: &DomainState| match s.voice_roster_changed() {
            DeltaKind::VoiceRosterChanged { counts, .. } => {
                [here, other].map(|c| counts.joins_in(ChannelId::new(c).unwrap()))
            }
            other => panic!("{other:?}"),
        };
        let mut s = state();
        let me = s.me().unwrap().id.get();
        s.apply_voice_state(&voice_row(me, here, false));
        s.list_voice_state(&voice_row(50, here, false));
        let nobody = joins(&s);
        assert_eq!(nobody, [0, 0], "the user, and who was there");
        let roster = roster_of(&s.voice_roster_changed());
        s.apply_voice_state(&voice_row(99, here, false));
        s.apply_voice_left(ChannelId::new(here).unwrap(), UserId::new(99).unwrap());
        assert_eq!(roster_of(&s.voice_roster_changed()), roster);
        let once = joins(&s);
        assert!(once[0] > 0 && once[1] == 0, "{once:?}");
        // A mute is no join, nor is a join elsewhere one here. Where the
        // user is does not matter; a move here is a join.
        s.apply_voice_state(&voice_row(50, here, true));
        s.apply_voice_state(&voice_row(me, other, false));
        s.apply_voice_state(&voice_row(99, other, false));
        let moved = joins(&s);
        assert!(moved[0] == once[0] && moved[1] > 0, "{moved:?}");
        s.apply_voice_state(&voice_row(99, here, false));
        assert!(joins(&s)[0] > moved[0]);
        // A `ready` counts only who was not there before it.
        let before = joins(&s);
        let mut ready = |rows: &[VoiceStateRow]| {
            s.apply_ready(&[], Capabilities::default(), rows, None);
            joins(&s)
        };
        let all = [50, 99].map(|user| voice_row(user, here, false));
        assert_eq!(ready(&all), before);
        assert_eq!(ready(&all[..1]), before);
        assert!(ready(&all)[0] > before[0]);
    }

    /// The count of a channel rises with each join however many other
    /// channels are joined around it.
    #[test]
    fn joins_in_many_channels_hide_none() {
        let mut counts = RosterCounts::default();
        let ch = |id| ChannelId::new(id).unwrap();
        for _ in 0..3 {
            let before = counts.joins_in(ch(1));
            counts.joined(ch(1));
            (2..200).for_each(|id| counts.joined(ch(id)));
            assert!(counts.joins_in(ch(1)) > before);
        }
    }

    /// The roster delta goes out for a change only: a new or changed row,
    /// the leave of a user from the channel they are in, a `ready` with
    /// another roster; never for the same row again or a leave of another
    /// channel.
    #[test]
    fn the_voice_roster_changes_only_when_a_row_does() {
        let mut s = state();
        let a = voice_row(2, 10, false);
        assert!(s.apply_voice_state(&a), "a join");
        assert_eq!(
            roster_of(&s.voice_roster_changed()),
            std::slice::from_ref(&a)
        );
        assert!(!s.apply_voice_state(&a), "the same row again");
        let muted = voice_row(2, 10, true);
        assert!(s.apply_voice_state(&muted), "a mute");
        assert!(
            !s.apply_voice_left(ChannelId::new(11).unwrap(), UserId::new(2).unwrap()),
            "a leave of another channel"
        );
        assert_eq!(roster_of(&s.voice_roster_changed()), [muted], "row kept");
        assert!(s.apply_voice_left(ChannelId::new(10).unwrap(), UserId::new(2).unwrap()));
        assert!(roster_of(&s.voice_roster_changed()).is_empty());

        let ready = |s: &mut DomainState, voice: &[VoiceStateRow]| {
            s.apply_ready(&[], Capabilities::default(), voice, None)
                .iter()
                .filter(|k| matches!(k, DeltaKind::VoiceRosterChanged { .. }))
                .map(roster_of)
                .collect::<Vec<_>>()
        };
        let b = voice_row(3, 10, false);
        assert_eq!(
            ready(&mut s, std::slice::from_ref(&b)),
            [vec![b.clone()]],
            "another roster"
        );
        assert!(ready(&mut s, &[b]).is_empty(), "the same roster");
    }
}
