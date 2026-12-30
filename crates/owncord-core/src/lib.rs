//! `owncord-core` (L2).
//!
//! Owns: Per-server `ServerSession`: connection state machine (auth, resume,
//! replay, gap detection, liveness, backoff), domain state and reducers
//! producing `Delta`s, subscriptions and staleness, focus derivation from
//! `VisiblePanes`, the outbox, history windows, capabilities, server clock.
//!
//! Never: No GPUI, no LiveKit, no audio devices, no OS calls.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Concurrency
//! notes (tasks, queues, locks, ordering): `docs/architecture/session.md`.

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub mod accumulator;
mod affordances;
mod api;
pub mod asset_api;
pub mod channels_api;
pub mod delta;
pub mod dm_api;
pub mod error;
pub mod history;
pub mod outbox;
pub mod posting;
pub mod privacy_api;
pub mod profile_api;
mod reply;
pub mod rows;
pub mod search;
pub mod session;
pub mod state;
pub mod upload_api;
pub mod warm;

pub use accumulator::{
    DeltaAccumulator, DeltaSink, DeltaView, PushOutcome, SharedAccumulator, WINDOW_OVERFLOW_ROWS,
};
pub use affordances::{Affordances, affordances};
pub use api::BoxFuture;
pub use asset_api::{AssetSource, NoAssets, RestAssets};
pub use channels_api::{
    ChannelCategory, ChannelChanges, ChannelOp, ChannelPassword, ChannelPlace, ChannelsSource,
    NewChannel, NoChannels, RestChannels,
};
pub use delta::{
    Delta, DeltaGroup, DeltaKind, HistoryEdge, JumpLanding, Rev, RosterCounts, WindowKey,
};
pub use dm_api::{DmSource, NoDms, RequestDecision, RestDms};
pub use error::{ApiError, Busy, SessionError, TerminalReason};
pub use history::{HistoryQuery, HistorySource, RestHistory, ThreadQuery};
pub use outbox::{Delivery, Outbox, OutboxError, ReplyTo, StoredSend, Unsent, UnsentSink};
pub use posting::{PostingFacts, PostingLock, posting_lock, voice_chat_on};
pub use privacy_api::{
    DmPrivacy, NoPrivacy, PrivacyCall, PrivacyReply, PrivacySource, RestPrivacy,
};
pub use profile_api::{
    MAX_NOTE_CHARS, NoProfile, ProfileChanges, ProfileEdit, ProfileSource, RestProfile,
};
pub use rows::{
    AnsweredCall, Byline, CallsView, CardOffer, CategoryRow, ChannelRow, DmPeer, DmRow, EmojiRow,
    FailReason, ForumBoard, ForumSort, ForumTag, GameActivity, InboxState, IncomingCall, LinkCards,
    ListeningActivity, MemberRow, MemberTimeout, Mentions, MessageKey, MessageRow,
    ModerationChanges, Opening, OutgoingCall, PollAnswerRow, PollRow, PostRank, PostRow,
    PresenceRow, Reaction, ReplyRef, ReplySnippet, RequestPreview, RequestRow, RequestSender,
    RingPhase, RoleRow, RowState, ServerPolicies, StickerRow, TimeLeft, UnreadRow, VoiceRoom,
    VoiceRules, is_sticker_text, rich_of, warm_markup,
};
pub use search::{
    NoSearch, RestSearch, SEARCH_PAGE, SearchFailure, SearchRequest, SearchSort, SearchSource,
};
pub use session::{
    AlertMemory, AlertSink, AttemptId, Backoff, CallAction, CallEvent, CommandRoom,
    ConnectionState, Connector, DropCause, ForwardAction, FrameReader, FrameWriter, GroupDmOp,
    HeldFiles, LeaveOutcome, LiveAlert, NewPost, OwnVideo, PollAction, PollDraft, PollProblem,
    PostOutcome, ReplayGate, SelfState, SendTicket, ServerSession, SessionCommand, SessionConfig,
    SessionCounters, SessionExit, SessionHandle, SessionParams, Socket, SubAction, Subscriptions,
    SystemClock, TransportConnector, VisiblePanes, VoiceFrame, VoiceSignal, WallClock,
    new_request_id,
};
pub use state::{
    BlockRead, BlockState, ListRead, RequestRead, RequestState, ServerState, emoji_by_shortcode,
};
pub use upload_api::{NoUploads, RestUploads, UploadSource};
pub use warm::{WARM_COUNTERS_EVERY, WARM_FINAL_SAVE, WARM_SAVE_EVERY, Warm, WarmSink, WarmStart};

// Module paths other crates name; each only re-exports.

/// Message and call actions, and what may be done with a message.
pub mod actions {
    pub use crate::affordances::{Affordances, affordances};
    pub use crate::session::{ActionOutcome, CallAction, MessageAction};
}

/// The future the source traits return, and the random part of a wait.
pub mod connection {
    pub use crate::api::BoxFuture;
    pub use crate::session::jitter;
}

/// Forum boards, their posts and the outcome of a new one.
pub mod forums {
    pub use crate::rows::{ForumBoard, ForumSort, ForumTag, Opening, PostRank, PostRow, has_a_tag};
    pub use crate::session::{NewPost, PostOutcome};
}

/// The game the viewer is playing.
pub mod game {
    pub use crate::session::PlayedGame;
}

/// The song the viewer is listening to.
pub mod song {
    pub use crate::session::PlayedSong;
}

/// Polls and the draft of a new one.
pub mod polls {
    pub use crate::rows::{PollAnswerRow, PollRow, TimeLeft};
    pub use crate::session::{PollAction, PollDraft, PollProblem};
}

/// The viewer's status.
pub mod presence {
    pub use crate::rows::StatusTimer;
    pub use crate::session::PresenceChange;
}

/// Threads and what the viewer may ask of one.
pub mod threads {
    pub use crate::rows::{ThreadRights, ThreadRow};
    pub use crate::session::{ThreadAction, auto_archive_is_valid, thread_name_is_valid};
}
