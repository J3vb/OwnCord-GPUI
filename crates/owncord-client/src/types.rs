//! Types the app crates (`owncord-viewmodel`, `owncord-ui`, `feat-*`,
//! `owncord-app`) use, re-exported so they depend on `owncord-client` only
//! (section 2.4, "client (types)").

pub use crate::calls::DmCallOutcome;
pub use crate::flow::FailureKind;
pub use crate::unsent::SavedDraft;
pub use crate::voice::{CallMedia, CallStatus, Resumes, VoiceNotice};
pub use crate::voice_trust::{KeyChange, TrustedKey};
pub use owncord_core::ThreadQuery;
pub use owncord_core::actions::{
    ActionOutcome, Affordances, CallAction, MessageAction, affordances,
};
pub use owncord_core::forums::{
    ForumBoard, ForumSort, ForumTag, NewPost, Opening, PostOutcome, PostRank, PostRow, has_a_tag,
};
pub use owncord_core::polls::{
    PollAction, PollAnswerRow, PollDraft, PollProblem, PollRow, TimeLeft,
};
pub use owncord_core::presence::PresenceChange;
pub use owncord_core::state::HISTORY_ROWS;
pub use owncord_core::threads::{
    ThreadAction, ThreadRights, ThreadRow, auto_archive_is_valid, thread_name_is_valid,
};
pub use owncord_core::{
    AlertSink, AnsweredCall, AttemptId, Byline, CallEvent, CallsView, ChannelRow, ConnectionState,
    Delta, DeltaGroup, DeltaKind, DeltaSink, DmPeer, DmRow, EmojiRow, FailReason, ForwardAction,
    GameActivity, HistoryEdge, InboxState, IncomingCall, JumpLanding, ListeningActivity, LiveAlert,
    MemberRow, MemberTimeout, Mentions, MessageKey, MessageRow, ModerationChanges, OutgoingCall,
    PresenceRow, Reaction, ReplyRef, ReplySnippet, ReplyTo, RequestPreview, RequestRow,
    RequestSender, Rev, RingPhase, RoleRow, RosterCounts, RowState, SEARCH_PAGE, SearchFailure,
    SearchRequest, SearchSort, SharedAccumulator, StickerRow, TerminalReason, UnreadRow,
    VisiblePanes, VoiceRoom, VoiceRules, WindowKey, is_sticker_text, rich_of,
};
pub use owncord_core::{
    CategoryRow, ChannelCategory, ChannelChanges, ChannelOp, ChannelPassword, ChannelPlace,
    NewChannel,
};
pub use owncord_core::{
    LinkCards, PostingFacts, PostingLock, ServerPolicies, posting_lock, voice_chat_on,
};
pub use owncord_persist::AppPaths;
pub use owncord_proto::RequestId;
pub use owncord_proto::payloads::{
    Attachment, CallEnd, CallLog, ChannelKind, GroupEvent, ImageHash, ImportedAuthor, JoinAlarm,
    LinkPreview, LinkPreviewImage, MAX_MESSAGE_CHARS, MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS,
    MAX_POLL_QUESTION_CHARS, MAX_POST_TAGS, MAX_THREAD_NAME_CHARS, MAX_VOICE_STATUS_CHARS,
    MIN_POLL_ANSWERS, MessageForward, MessageKind, MessagePoll, MessageSticker, NotificationLevel,
    POLL_HOURS, PollAnswer, PollCount, PollResults, ReactionAction, ReactionUser, RegistrationMode,
    SearchHit, SearchPage, SearchUser, ServerInfo, ServerRetention, ThreadInfo, ThreadPage,
    Timestamp, UploadPolicy, UserStatus, VoiceQuality, VoiceRoomWarning, VoiceStateRow,
    VoiceWatching, WebhookAuthor, message_too_long,
};
pub use owncord_proto::{
    CategoryId, ChannelId, ChatMessageKind, ClientMessageId, DmRequestId, MessageId, RoleId,
    SessionId, TagId, UserId, WsErrorCode, permissions,
};
pub use owncord_transport::{
    AddrError, PendingCert, PicturePlace, PinSnapshot, PinStore, ServerAddr, ServerKey, Unreached,
    UploadError, VoiceNote,
};
pub use owncord_voice_api::{
    AppIcon, Arrived, CallOwnership, CameraProblem, CameraQuality, CameraState, DeviceId,
    DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus, DisconnectReason,
    E2eeFailure, EngineState, Facing, GivesWay, InfoWatch, JoinAttempt, MicLevel, MicPreview,
    PeerSecurity, PeerTrust, PeerVolume, Picture, PictureSize, ScreenShare, ScreenShareProblem,
    ScreenShareState, ScreenSource, ShareMode, ShareQuality, ShareRights, ShareTest,
    ShareableScreen, SharedSound, SoundApp, SoundAppId, SoundShareProblem, SoundShareState,
    SoundSource, SoundTarget, StreamCopy, StreamInfo, StreamLimit, TalkGate, Traffic, VideoKind,
    VideoSource, VideoState, VideoView, VideoViews, VoiceError, VoiceOwner,
};
pub use secrecy::{ExposeSecret, SecretString};
