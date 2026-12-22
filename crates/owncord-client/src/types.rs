//! Types the app crates (`owncord-viewmodel`, `owncord-ui`, `feat-*`,
//! `owncord-app`) use, re-exported so they depend on `owncord-client` only
//! (section 2.4, "client (types)").

pub use crate::flow::FailureKind;
pub use crate::unsent::SavedDraft;
pub use crate::voice::{CallMedia, CallStatus, VoiceNotice};
pub use owncord_core::ThreadQuery;
pub use owncord_core::actions::{ActionOutcome, Affordances, MessageAction, affordances};
pub use owncord_core::threads::{
    ThreadAction, ThreadRights, ThreadRow, auto_archive_is_valid, thread_name_is_valid,
};
pub use owncord_core::{
    AlertSink, AttemptId, Byline, ChannelRow, ConnectionState, Delta, DeltaGroup, DeltaKind,
    DeltaSink, DmPeer, DmRow, EmojiRow, FailReason, GameActivity, HistoryEdge, InboxState,
    JumpLanding, ListeningActivity, LiveAlert, MemberRow, MemberTimeout, Mentions, MessageKey,
    MessageRow, PresenceRow, Reaction, ReplyRef, ReplySnippet, ReplyTo, RequestPreview, RequestRow,
    RequestSender, Rev, RoleRow, RowState, SEARCH_PAGE, SearchFailure, SearchRequest, SearchSort,
    SharedAccumulator, TerminalReason, UnreadRow, VisiblePanes, WindowKey, rich_of,
};
pub use owncord_core::{
    CallRow, LinkCards, PostingFacts, PostingLock, ServerPolicies, posting_lock,
};
pub use owncord_persist::AppPaths;
pub use owncord_proto::RequestId;
pub use owncord_proto::payloads::{
    Attachment, ChannelKind, GroupEvent, ImageHash, ImportedAuthor, LinkPreview, LinkPreviewImage,
    MAX_MESSAGE_CHARS, MAX_THREAD_NAME_CHARS, MessageKind, MessageSticker, NotificationLevel,
    ReactionAction, ReactionUser, RegistrationMode, SearchHit, SearchPage, SearchUser, ServerInfo,
    ServerRetention, ThreadInfo, Timestamp, UploadPolicy, UserStatus, VoiceStateRow, WebhookAuthor,
    message_too_long,
};
pub use owncord_proto::{
    CategoryId, ChannelId, ChatMessageKind, ClientMessageId, DmRequestId, MessageId, RoleId,
    SessionId, UserId, WsErrorCode,
};
pub use owncord_transport::{AddrError, PendingCert, PinStore, ServerAddr, ServerKey, UploadError};
pub use owncord_voice_api::{
    CallOwnership, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus,
    DisconnectReason, E2eeFailure, EngineState, JoinAttempt, MicLevel, PeerVolume, VoiceError,
    VoiceOwner,
};
pub use secrecy::{ExposeSecret, SecretString};
