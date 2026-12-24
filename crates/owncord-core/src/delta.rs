//! The delta contract (section 4.4): what the reducer tells the view models.
//!
//! Every delta carries its `session_id`, the per-session state revision
//! `rev`, and rows as `Arc`s. Deltas produced by one source event form a
//! [`DeltaGroup`]; groups are applied in source order and never split.

use std::collections::BTreeMap;
use std::sync::Arc;

use owncord_proto::payloads::VoiceStateRow;
use owncord_proto::{ChannelId, ClientMessageId, MessageId, SessionId, UserId};

use crate::rows::{
    CategoryRow, ChannelRow, DmRow, EmojiRow, MemberRow, MemberTimeout, MessageKey, MessageRow,
    PresenceRow, RoleRow, ServerPolicies, StickerRow, UnreadRow,
};

/// A per-session state revision. Strictly increasing within a session: one
/// step per source event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Rev(pub u64);

impl Rev {
    /// The next revision (saturating).
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// One open conversation's message window (main channel, thread, DM
/// popup). Step 1 keys windows by channel: one window per conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowKey(pub ChannelId);

/// One end of a window's history (section 4.8, history paging).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HistoryEdge {
    /// More rows exist past this end and can be loaded.
    #[default]
    More,
    /// A page for this end is being read.
    Loading,
    /// The last read for this end failed; loading again retries it.
    Failed,
    /// Nothing exists past this end (the channel's first message, or the
    /// live tail).
    End,
}

/// How a jump to a message ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpLanding {
    /// The window holds the message.
    Found,
    /// The message no longer exists.
    Gone,
    /// The history around it could not be read.
    Failed,
}

/// Voice channels whose joins [`RosterCounts`] tells apart.
const COUNTED_CHANNELS: usize = 64;

/// What a voice roster went through, for the sounds of a join and a leave.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RosterCounts {
    /// How often the server sent the roster again as a whole: when it moved,
    /// who is missing from it did not leave just now.
    pub resyncs: u64,
    joins: u64,
    /// The number of the last join into each channel.
    last: BTreeMap<ChannelId, u64>,
    /// The newest of those no longer in `last`.
    earlier: u64,
}

impl RosterCounts {
    /// Rises whenever somebody else comes into `channel`, also for one who
    /// is gone again before the roster is looked at. Who was there when the
    /// user joined does not count.
    pub fn joins_in(&self, channel: ChannelId) -> u64 {
        self.last.get(&channel).copied().unwrap_or(self.earlier)
    }

    pub(crate) fn joined(&mut self, channel: ChannelId) {
        self.joins += 1;
        self.last.insert(channel, self.joins);
        if self.last.len() > COUNTED_CHANNELS
            && let Some((oldest, at)) = (self.last.iter())
                .min_by_key(|(_, at)| **at)
                .map(|(c, at)| (*c, *at))
        {
            self.last.remove(&oldest);
            self.earlier = at;
        }
    }
}

/// What changed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeltaKind {
    /// New rows at the end of a window, in order.
    MessagesAppended {
        /// The window.
        window: WindowKey,
        /// The rows.
        rows: Vec<Arc<MessageRow>>,
    },
    /// Older history before the first row of a window, in order. Contract:
    /// every row is new to the window and older than its first row, so the
    /// view never filters (an accumulator merge into this delta would be
    /// lost by a filter). Section 4.8, history paging.
    MessagesPrepended {
        /// The window.
        window: WindowKey,
        /// The rows, oldest first.
        rows: Vec<Arc<MessageRow>>,
    },
    /// Rows left the window without being deleted: the far end of a window
    /// that grew past its cap, or a trim back to the live size (section
    /// 4.8). The keys form runs at the window's start or end.
    MessagesUnloaded {
        /// The window.
        window: WindowKey,
        /// The rows that left.
        keys: Vec<MessageKey>,
    },
    /// A row changed in place (edit, echo state change).
    MessageReplaced {
        /// The window.
        window: WindowKey,
        /// The new row; its key names the row it replaces.
        row: Arc<MessageRow>,
    },
    /// A row left the window (deleted, or evicted past the resident cap).
    MessageRemoved {
        /// The window.
        window: WindowKey,
        /// The row.
        key: MessageKey,
    },
    /// A local echo became the server row: in place, or below the server
    /// rows with lower ids when it was confirmed after them.
    EchoReconciled {
        /// The window.
        window: WindowKey,
        /// The echo's id.
        local: ClientMessageId,
        /// The server row that replaces it.
        row: Arc<MessageRow>,
    },
    /// The whole window, outbox echoes included (section 4.6): replaces
    /// every row the view holds for it.
    WindowSnapshot {
        /// The window.
        window: WindowKey,
        /// The revision the snapshot was built at.
        rev: Rev,
        /// Every row, oldest first.
        rows: Arc<[Arc<MessageRow>]>,
        /// The window has no live subscription (section 4.8).
        stale: bool,
    },
    /// The window's subscription changed (section 4.8).
    WindowFreshness {
        /// The window.
        window: WindowKey,
        /// Stale when `true`.
        stale: bool,
    },
    /// How far a window reaches into its history at each end. Sent when an
    /// edge changes; last write wins per window. A `WindowSnapshot` does not
    /// reset the edges: the reducer sends this after it when they changed.
    HistoryChanged {
        /// The window.
        window: WindowKey,
        /// Older than the first row.
        older: HistoryEdge,
        /// Newer than the last row: anything but `End` means the window is
        /// detached from the live tail and live messages are not added.
        newer: HistoryEdge,
    },
    /// The answer to a jump to a message (`ClientHandle::jump_to_message`):
    /// after the window's rows (a snapshot of the history around the
    /// message, or the rows it already held), the view scrolls to the
    /// message and marks it. Unless `landing` is
    /// [`JumpLanding::Found`] the window shows what it holds. Last write
    /// wins per window; a later snapshot of the window does not drop it.
    JumpTarget {
        /// The window.
        window: WindowKey,
        /// The message jumped to.
        message: MessageId,
        /// How the jump ended.
        landing: JumpLanding,
    },
    /// The channel tree changed; carries the whole sorted tree. Unchanged
    /// rows keep their `Arc` across `ready` diffs.
    ChannelTreeChanged {
        /// Every visible channel, in sidebar order.
        channels: Arc<[Arc<ChannelRow>]>,
    },
    /// A channel was deleted or hidden.
    ChannelRemoved {
        /// The channel.
        channel: ChannelId,
    },
    /// A member joined or changed.
    MemberChanged {
        /// The member.
        row: Arc<MemberRow>,
    },
    /// A member left or was removed.
    MemberRemoved {
        /// The user.
        user: UserId,
    },
    /// Every member with their presence, from `ready`: replaces the
    /// session's member list. Unchanged rows keep their `Arc`.
    MembersSnapshot {
        /// Every member and their presence, by user id.
        members: Arc<[(Arc<MemberRow>, Arc<PresenceRow>)]>,
    },
    /// A user's presence.
    PresenceChanged {
        /// The user.
        user: UserId,
        /// The whole presence (status, custom status, activity, ...).
        presence: Arc<PresenceRow>,
    },
    /// The server's whole role list, highest position first.
    RolesChanged {
        /// Every role.
        roles: Arc<[Arc<RoleRow>]>,
    },
    /// The active member timeouts this viewer may see (the whole list).
    TimeoutsChanged {
        /// Every active timeout, by user id.
        timeouts: Arc<[MemberTimeout]>,
    },
    /// A channel's or DM's unread counters.
    UnreadChanged {
        /// The channel or DM.
        channel: ChannelId,
        /// The counters.
        unread: UnreadRow,
    },
    /// Who is in which voice channel of this server (the whole roster, by
    /// user id; the channel tree lists them under their channel, D-27). Last
    /// write wins per session.
    VoiceRosterChanged {
        /// Every voice participant, by user id.
        roster: Arc<[VoiceStateRow]>,
        /// What came to it.
        counts: RosterCounts,
    },
    /// The DM call state: what rings here, the user's own ring and the call
    /// they are in. Last write wins.
    CallsChanged {
        /// The whole state.
        calls: Arc<crate::calls::CallsView>,
    },
    /// The running session of every server voice channel in use, by channel
    /// id. Last write wins.
    VoiceRoomsChanged {
        /// Every session.
        rooms: Arc<[crate::voice_rooms::VoiceRoom]>,
    },
    /// The set of users typing in a channel.
    TypingChanged {
        /// The channel.
        channel: ChannelId,
        /// Who is typing.
        users: Arc<[UserId]>,
    },
    /// Slow mode holds the viewer back in `channel` from `at` on: the server
    /// took a message of theirs, or refused one for coming too soon. How
    /// long is the channel's [`crate::rows::ChannelRow::slow_mode`]. Last
    /// write wins per channel.
    SlowModeStarted {
        /// The channel.
        channel: ChannelId,
        /// Since when.
        at: std::time::Instant,
    },
    /// The viewer's open DMs, most recent first (the whole list; last
    /// write wins). A DM that left the list also gets a `ChannelRemoved`.
    DmsChanged {
        /// Every open DM.
        dms: Arc<[Arc<DmRow>]>,
    },
    /// The viewer's waiting DM message requests, newest first (the whole
    /// list; last write wins). The Direct button's request count is the
    /// list's length: only waiting requests are held.
    DmRequestsChanged {
        /// Every waiting request.
        requests: Arc<[Arc<crate::dm_requests::RequestRow>]>,
    },
    /// The users the viewer has blocked, by id (the whole list; last write
    /// wins).
    BlocksChanged {
        /// Every blocked user.
        users: Arc<[UserId]>,
    },
    /// Where the message request list stands. Last write wins; a session
    /// starts at [`crate::dm_requests::InboxState::Reading`].
    DmInboxChanged {
        /// The state.
        state: crate::dm_requests::InboxState,
    },
    /// The server's policies (upload limits, member activity, video cap,
    /// notification default, voice text chat). Last write wins.
    PoliciesChanged {
        /// The whole set.
        policies: Arc<ServerPolicies>,
    },
    /// A pins list of `channel` is stale: a message was pinned or unpinned
    /// (`chat_pinned`), whether or not a window holds it, or one that may
    /// be pinned was edited or deleted (pinned, or not loaded).
    PinsChanged {
        /// The channel or DM.
        channel: ChannelId,
    },
    /// A report or appeal changed, or a change may have been missed: an open
    /// Moderation Center reads again. Last write wins.
    ModerationChanged {
        /// The counters.
        changes: crate::moderation::ModerationChanges,
    },
    /// The viewer's sidebar pins, oldest first. Last write wins.
    SidebarPinsChanged {
        /// Pinned channels and DMs.
        channels: Arc<[ChannelId]>,
    },
    /// The category list (channel managers only), by position. Last write
    /// wins.
    CategoriesChanged {
        /// Every category.
        categories: Arc<[Arc<CategoryRow>]>,
    },
    /// The custom emoji set, by shortcode. Last write wins.
    EmojiChanged {
        /// Every custom emoji.
        emoji: Arc<[Arc<EmojiRow>]>,
    },
    /// The custom sticker set, by name ignoring case. Last write wins.
    StickersChanged {
        /// Every custom sticker.
        stickers: Arc<[Arc<StickerRow>]>,
    },
    /// The threads the session knows, by id. Last write wins.
    ThreadsChanged {
        /// Every known thread.
        threads: Arc<[Arc<crate::threads::ThreadRow>]>,
    },
    /// Barrier: the session ended (section 3.5 step 5). Nothing for this
    /// session follows it.
    SessionEnded,
}

impl DeltaKind {
    /// The message window this delta touches, if any.
    pub fn window(&self) -> Option<WindowKey> {
        match self {
            Self::MessagesAppended { window, .. }
            | Self::MessagesPrepended { window, .. }
            | Self::MessagesUnloaded { window, .. }
            | Self::HistoryChanged { window, .. }
            | Self::MessageReplaced { window, .. }
            | Self::MessageRemoved { window, .. }
            | Self::EchoReconciled { window, .. }
            | Self::WindowSnapshot { window, .. }
            | Self::WindowFreshness { window, .. }
            | Self::JumpTarget { window, .. } => Some(*window),
            _ => None,
        }
    }

    /// The channel this delta is about, if any (windows count as their
    /// channel).
    pub fn channel(&self) -> Option<ChannelId> {
        match self {
            Self::ChannelRemoved { channel }
            | Self::PinsChanged { channel }
            | Self::TypingChanged { channel, .. }
            | Self::SlowModeStarted { channel, .. }
            | Self::UnreadChanged { channel, .. } => Some(*channel),
            other => other.window().map(|w| w.0),
        }
    }

    /// Whether this delta is about the member list (members, presence,
    /// a member snapshot); a [`DeltaKind::MembersSnapshot`] replaces them.
    pub fn is_member_list(&self) -> bool {
        matches!(
            self,
            Self::MemberChanged { .. }
                | Self::MemberRemoved { .. }
                | Self::PresenceChanged { .. }
                | Self::MembersSnapshot { .. }
        )
    }

    /// Whether this delta carries a whole server-wide value of which only
    /// the newest pending one matters (policies, pins, categories, emoji,
    /// stickers, roles, timeouts, the voice roster, DM requests).
    pub fn is_whole_value(&self) -> bool {
        matches!(
            self,
            Self::PoliciesChanged { .. }
                | Self::SidebarPinsChanged { .. }
                | Self::CategoriesChanged { .. }
                | Self::EmojiChanged { .. }
                | Self::StickersChanged { .. }
                | Self::ThreadsChanged { .. }
                | Self::RolesChanged { .. }
                | Self::TimeoutsChanged { .. }
                | Self::VoiceRosterChanged { .. }
                | Self::CallsChanged { .. }
                | Self::VoiceRoomsChanged { .. }
                | Self::DmRequestsChanged { .. }
                | Self::BlocksChanged { .. }
                | Self::DmInboxChanged { .. }
                | Self::ModerationChanged { .. }
        )
    }

    /// The member this delta is about, if any.
    pub fn user(&self) -> Option<UserId> {
        match self {
            Self::MemberChanged { row } => Some(row.id),
            Self::MemberRemoved { user } | Self::PresenceChanged { user, .. } => Some(*user),
            _ => None,
        }
    }
}

/// One delta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    /// The session it belongs to; the UI drops deltas of sessions that are
    /// not live (section 3.4).
    pub session_id: SessionId,
    /// The state revision after the source event.
    pub rev: Rev,
    /// The change.
    pub kind: DeltaKind,
}

/// The deltas of one source event: applied together, never split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeltaGroup {
    /// The session.
    pub session_id: SessionId,
    /// The revision of the source event.
    pub rev: Rev,
    /// The deltas, in order.
    pub deltas: Vec<Delta>,
}

impl DeltaGroup {
    /// A group of `kinds` for `session_id` at `rev`.
    pub fn new(session_id: SessionId, rev: Rev, kinds: Vec<DeltaKind>) -> Self {
        Self {
            session_id,
            rev,
            deltas: kinds
                .into_iter()
                .map(|kind| Delta {
                    session_id,
                    rev,
                    kind,
                })
                .collect(),
        }
    }

    /// The number of deltas (the pump's work budget counts these).
    pub fn len(&self) -> usize {
        self.deltas.len()
    }

    /// Whether the group holds no delta.
    pub fn is_empty(&self) -> bool {
        self.deltas.is_empty()
    }
}
