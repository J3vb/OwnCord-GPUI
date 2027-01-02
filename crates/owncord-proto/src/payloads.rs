//! Hand-written payload shapes (D-12), each citing its section of OwnCord's
//! `docs/protocol.md` or `docs/api.md` at the pinned commit.
//!
//! Rules (section 5.2): structs ignore unknown fields (the additive rule);
//! a field is an `Option` or has a default only where the protocol says it
//! may be absent (checked by the type-flip contract test); secrets are
//! [`secrecy::SecretString`] and content-bearing types have a hand-written
//! `Debug` that prints ids and sizes only (LOG-3, KEY-5).

mod account;
mod actions;
mod calls;
mod channel_media;
mod channels;
mod chat;
mod connection;
mod device_code;
mod dm_requests;
mod dms;
mod forums;
mod forward;
mod gifs;
mod history;
mod link_preview;
mod members;
mod message;
mod moderation;
mod moderation_queue;
mod my_uploads;
mod own_moderation;
mod polls;
mod presence;
mod read_state;
mod ready;
mod rest;
mod search;
mod server;
mod sign_in;
mod threads;
mod uploads;
mod voice;
mod wire;

pub use account::{
    ApiToken, ApiTokens, ChangePasswordRequest, ConfirmTotpRequest, PartialChangeReply,
    PasswordRequest, RecoveryCodesReply, RecoveryKitReply, RecoveryKitStatus,
    SignOutEverywhereReply, SignedInDevice, SignedInDevices, TotpSetupReply,
};
pub use actions::{
    ChatBulkDeleted, ChatDelete, ChatEdit, ChatPinned, MAX_REACTION_CHARS, ReactionAction,
    ReactionAdd, ReactionCount, ReactionRemove, ReactionTarget, ReactionUpdate, ReactionUser,
    ReactionUsers, reaction_is_valid,
};
pub use calls::{
    CallDecline, CallDeclined, CallIncoming, CallRing, MAX_VOICE_STATUS_CHARS, VoiceChannelSession,
    VoiceModDeafen, VoiceModKick, VoiceModMove, VoiceModMute, VoiceRoomWarning, VoiceStatusSet,
};
pub use channel_media::{
    ChannelMediaItem, ChannelMediaMonth, ChannelMediaMonths, ChannelMediaPage, ChannelMediaUser,
};
pub use channels::{ChannelCreate, ChannelDelete, ChannelUpdate};
pub use chat::{
    ChannelFocus, ChatDeleted, ChatEdited, ChatSend, ChatSendOk, MAX_MESSAGE_CHARS, ThreadFocus,
    Timestamp, message_too_long,
};
pub use connection::{
    Auth, AuthError, AuthOk, ErrorFrame, GameActivityPolicy, MAX_IDENTITY_KEY_LEN,
    NotificationDefault, NotificationLevel, Ping, Pong, ReplaySource, SelfUser, ServerRestart,
    ServerSettings, UploadPolicy, VideoBitrateCap, VoiceTextChat,
};
pub use device_code::{
    DeviceCodeAdded, DeviceCodeApproval, DeviceCodeClaimed, DeviceCodeOpened, DeviceCodeOutcome,
    DeviceCodePoll, DeviceCodePollRequest, DeviceCodeRequest, DeviceCodeScan, DeviceCodeStatus,
    is_device_number,
};
pub use dm_requests::{
    DmRequest, DmRequestItem, DmRequestList, DmRequestPreview, DmRequestSender, DmRequestState,
};
pub use dms::{
    AddGroupMembersRequest, CreateGroupDmRequest, DmChannelClose, DmChannelOpen, DmList, DmSummary,
    DmUser, OpenDmReply, OpenDmRequest, RenameGroupDmRequest, TransferGroupOwnerRequest,
};
pub use forums::{
    ForumBlock, ForumPostCreate, ForumPostCreateOk, MAX_FORUM_TAGS, MAX_POST_TAGS,
    MAX_TAG_NAME_CHARS, OpeningMessage, PostInfo, WireForumTag,
};
pub use forward::{ChatForward, ChatForwardOk, MessageForward};
pub use gifs::{GifFavorite, GifFavoritesReply, GifFormats, GifMedia, GifResult, GifSearchReply};
pub use history::{AroundPage, MessagePage};
pub use link_preview::{
    ImageHash, LinkPreview, LinkPreviewImage, MAX_CARD_TEXT_BYTES, MAX_CARD_URL_BYTES,
    MAX_LINK_PREVIEWS, MessageLinkPreviews,
};
pub use members::{
    MemberBan, MemberJoin, MemberTimeouts, MemberUpdate, MemberUpdateBatch, RolesUpdate,
    UserUpdate, WireMember, WireRole, WireTimeout,
};
pub use message::{
    Attachment, CallLog, ChatMessage, GroupEvent, ImportedAuthor, MessageAuthor, MessageKind,
    MessageSticker, ReferencedAuthor, ReferencedMessage, WebhookAuthor,
};
pub use moderation::{
    AppealStatus, CommandReply, JoinAlarm, ModAction, ModActionKind, ModQueue, PluginBroadcast,
    QueueState,
};
pub use moderation_queue::{
    ActionKind, ActionRow, AppealDetail, AppealRow, EvidenceFile, EvidenceRow, EvidenceWithheld,
    ReportDetail, ReportEvent, ReportNote, ReportOutcome, ReportReason, ReportRow, ReportStep,
    ReportTarget,
};
pub use my_uploads::{StorageUsage, UploadState, UploadedFile, UploadsReply};
pub use own_moderation::{MyAppeal, MyReport, OwnAction, OwnAppealRef};
pub use polls::{
    MAX_POLL_ANSWER_CHARS, MAX_POLL_ANSWERS, MAX_POLL_QUESTION_CHARS, MIN_POLL_ANSWERS,
    MessagePoll, NewPollAnswer, POLL_HOURS, PollAnswer, PollCount, PollCreate, PollCreateOk,
    PollEnd, PollEndOk, PollResults, PollUpdate, PollVote, PollVoteOk,
};
pub use presence::{
    ActivityUpdate, ListeningUpdate, Presence, PresenceBatch, PresenceUpdate, ReadyActivity,
    ReadyListening, SharedGame, SharedSong, Typing, TypingStart, UserStatus, WireActivity,
    WireListening,
};
pub use read_state::{
    ActivityEntry, ChannelActivity, MarkRead, MarkUnread, MentionCount, ReadState,
};
pub use ready::{
    Capabilities, ChannelKind, Ready, ReadyCategory, ReadyChannel, ReadyThread, VoiceStateRow,
};
pub use rest::RestError;
pub use search::{SearchHit, SearchPage, SearchSticker, SearchUser};
pub use server::{
    ChannelCategories, EmojiUpdate, HealthReply, NsfwAck, RegistrationMode, ServerInfo,
    ServerRetention, ServerSettingsUpdate, SidebarPin, SidebarPinOk, SidebarPins,
    SidebarPinsUpdate, StickerUpdate, UploadPolicyUpdate, WireCategory, WireEmoji, WireSticker,
};
pub use sign_in::{
    LoginOutcome, LoginReply, LoginRequest, RecoverRequest, RegisterOutcome, RegisterReply,
    RegisterRequest, RestUser, VerifyTotpRequest,
};
pub use threads::{
    AUTO_ARCHIVE_MINUTES, MAX_THREAD_NAME_CHARS, ThreadChanged, ThreadCreate, ThreadCreateOk,
    ThreadDelete, ThreadDeleted, ThreadFollow, ThreadFollowOk, ThreadFollowUpdate, ThreadInfo,
    ThreadPage, ThreadUpdate, ThreadUpdateOk,
};
pub use uploads::UploadReply;
pub use voice::{
    CallEnd, VoiceCamera, VoiceConfig, VoiceDeafen, VoiceDisconnected, VoiceE2eeAnnounceIn,
    VoiceE2eeAnnounceOut, VoiceE2eeOfferIn, VoiceE2eeOfferOut, VoiceJoin, VoiceLeaveRequest,
    VoiceLeft, VoiceMoved, VoiceMute, VoiceQuality, VoiceRosterFrame, VoiceScreenshare, VoiceSpeak,
    VoiceSpeaking, VoiceStateFrame, VoiceTokenFrame, VoiceTokenRefresh, VoiceWatch, VoiceWatching,
};
pub use wire::Entries;

use crate::{ClientMsgType, ServerMsgType};
use secrecy::{ExposeSecret, SecretString};
use serde::Serializer;

/// A payload this client sends over the WebSocket.
pub trait ClientPayload: serde::Serialize {
    /// The message type that carries it.
    const TYPE: ClientMsgType;
}

/// A payload this client decodes from the WebSocket.
pub trait ServerPayload: serde::de::DeserializeOwned {
    /// The message type that carries it.
    const TYPE: ServerMsgType;
}

/// Serialises a secret as a plain string. The only place a secret leaves its
/// box for the wire; used through `#[serde(serialize_with)]`.
pub(crate) fn expose_secret<S: Serializer>(secret: &SecretString, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(secret.expose_secret())
}

/// [`expose_secret`] for a field left out when `None`.
pub(crate) fn expose_secret_opt<S: Serializer>(
    secret: &Option<SecretString>,
    s: S,
) -> Result<S::Ok, S::Error> {
    match secret {
        Some(secret) => expose_secret(secret, s),
        None => s.serialize_none(),
    }
}

/// `skip_serializing_if` for flags the protocol treats as absent when false.
pub(crate) fn is_false(v: &bool) -> bool {
    !*v
}
