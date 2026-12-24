//! `owncord-core` (L2).
//!
//! Owns: Per-server `ServerSession`: connection state machine (auth, resume,
//! replay, gap detection, liveness, backoff), domain state and reducers
//! producing `Delta`s, subscriptions and staleness, focus derivation from
//! `VisiblePanes`, the outbox, history windows, capabilities, server clock.
//!
//! Never: No GPUI, no LiveKit, no audio devices, no OS calls.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Concurrency
//! notes (tasks, queues, locks, ordering): `docs/architecture-notes/session.md`.

pub mod accumulator;
pub mod actions;
pub mod alerts;
pub mod asset_api;
pub mod blocks;
pub mod calls;
pub mod channels_api;
pub mod connection;
pub mod delta;
pub mod dm_api;
pub mod dm_requests;
pub mod dms;
pub mod error;
pub mod forums;
pub mod game;
pub mod history;
pub mod members;
pub mod moderation;
pub mod outbox;
pub mod polls;
pub mod posting;
pub mod presence;
pub mod privacy_api;
pub mod profile_api;
pub mod read_state;
pub mod rows;
pub mod search;
pub mod server_state;
pub mod session;
pub mod state;
pub mod subscriptions;
pub mod threads;
pub mod typing;
pub mod upload_api;
pub mod voice_rooms;
pub mod warm;

pub use accumulator::{
    DeltaAccumulator, DeltaSink, DeltaView, PushOutcome, SharedAccumulator, WINDOW_OVERFLOW_ROWS,
};
pub use actions::CallAction;
pub use alerts::{AlertMemory, AlertSink, LiveAlert, ReplayGate};
pub use asset_api::{AssetSource, NoAssets, RestAssets};
pub use blocks::{BlockRead, BlockState};
pub use calls::{AnsweredCall, CallEvent, CallsView, IncomingCall, OutgoingCall, RingPhase};
pub use channels_api::{
    ChannelCategory, ChannelChanges, ChannelOp, ChannelPassword, ChannelPlace, ChannelsSource,
    NewChannel, NoChannels, RestChannels,
};
pub use connection::{
    Backoff, Connector, FrameReader, FrameWriter, SessionConfig, Socket, SystemClock,
    TransportConnector, WallClock,
};
pub use delta::{
    Delta, DeltaGroup, DeltaKind, HistoryEdge, JumpLanding, Rev, RosterCounts, WindowKey,
};
pub use dm_api::{DmSource, NoDms, RequestDecision, RestDms};
pub use dm_requests::{
    InboxState, RequestPreview, RequestRead, RequestRow, RequestSender, RequestState,
};
pub use error::{ApiError, Busy, SessionError, TerminalReason};
pub use forums::{
    ForumBoard, ForumSort, ForumTag, NewPost, Opening, PostOutcome, PostRank, PostRow,
};
pub use history::{HistoryQuery, HistorySource, RestHistory, ThreadQuery};
pub use moderation::ModerationChanges;
pub use outbox::{Delivery, Outbox, OutboxError, ReplyTo, StoredSend, Unsent, UnsentSink};
pub use polls::{PollAction, PollAnswerRow, PollDraft, PollProblem, PollRow, TimeLeft};
pub use posting::{PostingFacts, PostingLock, posting_lock, voice_chat_on};
pub use privacy_api::{
    DmPrivacy, NoPrivacy, PrivacyCall, PrivacyReply, PrivacySource, RestPrivacy,
};
pub use profile_api::{
    MAX_NOTE_CHARS, NoProfile, ProfileChanges, ProfileEdit, ProfileSource, RestProfile,
};
pub use rows::{
    Byline, CardOffer, CategoryRow, ChannelRow, DmPeer, DmRow, EmojiRow, FailReason, GameActivity,
    LinkCards, ListeningActivity, MemberRow, MemberTimeout, Mentions, MessageKey, MessageRow,
    PresenceRow, Reaction, ReplyRef, ReplySnippet, RoleRow, RowState, ServerPolicies, StickerRow,
    UnreadRow, VoiceRules, is_sticker_text, rich_of, warm_markup,
};
pub use search::{
    NoSearch, RestSearch, SEARCH_PAGE, SearchFailure, SearchRequest, SearchSort, SearchSource,
};
pub use server_state::{ListRead, ServerState, emoji_by_shortcode};
pub use session::{
    AttemptId, CommandRoom, ConnectionState, ForwardAction, GroupDmOp, HeldFiles, LeaveOutcome,
    OwnVideo, SendTicket, ServerSession, SessionCommand, SessionCounters, SessionExit,
    SessionHandle, SessionParams, VoiceFrame, VoiceSignal, new_request_id,
};
pub use subscriptions::{SubAction, Subscriptions, VisiblePanes};
pub use upload_api::{NoUploads, RestUploads, UploadSource};
pub use voice_rooms::VoiceRoom;
pub use warm::{WARM_FINAL_SAVE, WARM_SAVE_EVERY, Warm, WarmSink, WarmStart};

// Layer edges from docs/architecture.md section 2.4 not used yet; their
// lanes replace these with real imports. `cargo xtask check-deps` keeps the
// edges inside the table.
use owncord_crypto as _;
use owncord_text as _;
