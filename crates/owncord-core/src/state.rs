//! Authoritative domain state on the tokio side and its reducers for
//! channels and messages (sections 4.1 to 4.3, 5.5).
//!
//! Only the session task owns a [`DomainState`]; every mutation goes
//! through the reducer functions here, which return the deltas the change
//! produced. Nothing here does I/O or awaits.

use crate::delta::{HistoryEdge, RosterCounts, WindowKey};
use crate::outbox::Outbox;
use crate::rows::{ChannelRow, MessageRow};
use owncord_proto::payloads::{Capabilities, VoiceE2eeAnnounceIn, VoiceWatching};
use owncord_proto::{ChannelId, MessageId, UserId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

mod blocks;
mod channels;
mod dm_requests;
mod dms;
mod everything;
mod gone;
mod jump;
mod loaded;
mod members;
mod messages;
mod moderation;
mod pages;
mod polls;
mod reactions;
mod read_state;
mod ready;
mod revalidate;
mod sends;
mod server;
mod threads;
mod typing;
mod voice;
mod window;
mod windows;

pub use blocks::{BlockRead, BlockState};
pub use dm_requests::{RequestRead, RequestState};
pub use dms::{DmDiff, DmState, unread_of};
use gone::Gone;
pub use jump::{AroundOutcome, JumpStart};
pub use members::{Members, ReadyMembers};
pub use messages::Arrival;
pub use pages::{PageDir, PageOutcome, PageTicket};
pub use reactions::RecheckTicket;
pub use read_state::{DmMarks, MARK_BATCH, MARK_INTERVAL, ReadPanes, ReadTracker};
pub use revalidate::FetchTicket;
pub use server::{ListRead, ServerState, emoji_by_shortcode};
pub use threads::Threads;
pub use typing::{TYPING_TTL, TypingState};
use window::RecentChange;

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
    /// `reactions`).
    recent_marks: VecDeque<(u64, MessageId, reactions::Mark)>,
    /// Rows a page brought while another user's reaction to them arrived:
    /// read again (`reactions`).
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
    /// Messages were deleted since `take_behind` last looked.
    thinned: bool,
}

/// The signed-in user as the reducer needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Me {
    /// User id.
    pub id: UserId,
    /// Display name for echoes.
    pub name: Arc<str>,
}

/// The per-session domain state.
#[derive(Debug, Default)]
pub struct DomainState {
    me: Option<Me>,
    channels: BTreeMap<ChannelId, Arc<ChannelRow>>,
    windows: BTreeMap<WindowKey, Window>,
    capabilities: Capabilities,
    voice: voice::Roster,
    voice_counts: RosterCounts,
    /// The latest `voice_e2ee_announce` of each peer, with the channel it
    /// was in when it announced (keys are per join).
    voice_keys: BTreeMap<UserId, (ChannelId, Arc<VoiceE2eeAnnounceIn>)>,
    /// What each peer in this user's voice channel watches and hears; those
    /// who do neither are left out.
    voice_watching: BTreeMap<UserId, VoiceWatching>,
    members: Members,
    server: ServerState,
    moderation: crate::rows::ModerationChanges,
    threads: crate::state::Threads,
    gone: Gone,
    typing: TypingState,
    read: ReadTracker,
    dms: DmState,
    requests: RequestState,
    blocks: BlockState,
    outbox: Outbox,
    dm_list_stale: bool,
    /// DMs that opened and whose counters wait for the list, each with the
    /// newest message heard of in it when the list was asked for.
    dms_uncounted: BTreeMap<ChannelId, Option<MessageId>>,
    /// DMs whose unread count the deletes brought to nothing, and whether the
    /// list was asked for since the last of those.
    dms_in_doubt: BTreeMap<ChannelId, bool>,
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
    pub fn moderation_mut(&mut self) -> &mut crate::rows::ModerationChanges {
        &mut self.moderation
    }

    /// The server-wide reducer, for the session's dispatch.
    pub fn server_mut(&mut self) -> &mut ServerState {
        &mut self.server
    }

    /// The member reducer, for the session's dispatch.
    pub fn members_mut(&mut self) -> &mut Members {
        &mut self.members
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
}

/// The first `max` of `ids`, each once: a list the views compare with others
/// for each drawing.
fn distinct<T: Copy + Ord>(ids: &[T], max: usize) -> Arc<[T]> {
    let mut seen = BTreeSet::new();
    let first = ids.iter().copied().filter(|id| seen.insert(*id));
    first.take(max).collect()
}

#[cfg(test)]
mod tests;
