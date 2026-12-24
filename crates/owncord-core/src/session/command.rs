//! The commands a session takes.

use std::sync::Arc;

use owncord_proto::{ChannelId, ClientMessageId, DmRequestId, MessageId, RequestId, UserId};
use secrecy::SecretString;
use tokio::sync::oneshot;

use super::{HeldFiles, LeaveOutcome, VoiceFrame, dm_requests, thread_actions};
use crate::actions::{ActionOutcome, MessageAction};
use crate::delta::WindowKey;
use crate::outbox::{OutboxError, ReplyTo};
use crate::rows::{FailReason, MessageRow};

/// A session command (UI -> client -> session).
#[non_exhaustive]
pub enum SessionCommand {
    /// Send a chat message through the outbox.
    Send {
        /// Correlation id for the first write.
        request: RequestId,
        /// Target channel.
        channel: ChannelId,
        /// Text.
        content: String,
        /// The message it replies to.
        replying: Option<ReplyTo>,
        /// Its files, still uploading: the message is held until
        /// [`SessionCommand::FilesReady`].
        files: Option<HeldFiles>,
        /// The minted `client_message_id`, or why the outbox refused it.
        reply: oneshot::Sender<Result<ClientMessageId, OutboxError>>,
    },
    /// Send a custom sticker through the outbox.
    SendSticker {
        /// Correlation id for the first write.
        request: RequestId,
        /// Target channel.
        channel: ChannelId,
        /// The sticker.
        sticker: owncord_proto::payloads::MessageSticker,
        /// The message it replies to.
        replying: Option<ReplyTo>,
        /// As in [`SessionCommand::Send`].
        reply: oneshot::Sender<Result<ClientMessageId, OutboxError>>,
    },
    /// The uploads of a held message are done: send it.
    FilesReady {
        /// The message.
        id: ClientMessageId,
        /// The uploads, in order.
        files: Arc<[owncord_proto::payloads::Attachment]>,
        /// When the server may forget them (this device's clock, Unix ms).
        until_ms: u64,
    },
    /// The uploads of a held message failed or were cancelled, or (`None`)
    /// run again.
    FilesHeld {
        /// The message.
        id: ClientMessageId,
        /// Why its row shows as failed.
        failed: Option<FailReason>,
    },
    /// User Retry of a failed message (same id).
    Retry {
        /// The message.
        id: ClientMessageId,
        /// The result.
        reply: oneshot::Sender<Result<(), OutboxError>>,
    },
    /// Discard a failed message.
    Discard {
        /// The message.
        id: ClientMessageId,
    },
    /// The viewer types in a channel: a `typing_start` goes out at most once
    /// per [`crate::typing::TYPING_SEND_INTERVAL`] and channel. Dropped
    /// while offline and where the viewer may not send.
    Typing {
        /// The channel, DM or thread.
        channel: ChannelId,
    },
    /// Reads the message requests again (Retry after a failed read).
    ReadRequests,
    /// Asks the server for a sign of life now (the connection test).
    /// Answered when its next `pong` arrives; dropped unanswered while
    /// offline, when the connection drops, or past [`MAX_PINGS`] waiting.
    Ping {
        /// Answered by the `pong`.
        reply: oneshot::Sender<()>,
    },
    /// Mark channels, DMs or threads as read without opening them: their
    /// badges clear at once, the marks go out as the rate allows (kept
    /// while offline).
    MarkRead {
        /// Which ones.
        channels: Vec<ChannelId>,
    },
    /// `voice_join` (the orchestrator decides `user_initiated`).
    VoiceJoin {
        /// The envelope id.
        request: RequestId,
        /// The voice channel.
        channel: ChannelId,
        /// Only for a user click.
        user_initiated: bool,
        /// The channel's password, when the user typed one.
        password: Option<SecretString>,
    },
    /// `voice_leave`, sent only for a call held here.
    VoiceLeave {
        /// Whether it reached the socket.
        reply: oneshot::Sender<LeaveOutcome>,
    },
    /// The orchestrator needs the call state again (the engine refused a
    /// call signal): a [`VoiceSignal::Resync`] follows, after any signals
    /// already waiting.
    VoiceResync,
    /// Read one page of older history into a window (section 4.8). Ignored
    /// while a page or revalidation of the window runs, or when nothing is
    /// older.
    LoadOlder {
        /// The window.
        window: WindowKey,
    },
    /// Read one page of newer history into a window detached from the live
    /// tail. Ignored otherwise.
    LoadNewer {
        /// The window.
        window: WindowKey,
    },
    /// The reader is at the live edge: trim loaded history back to the live
    /// size.
    ReleaseHistory {
        /// The window.
        window: WindowKey,
    },
    /// The reader saw `channel` up to `message` while scrolling through
    /// unread messages short of the end: it is read that far.
    Seen {
        /// The conversation.
        channel: ChannelId,
        /// The newest message seen.
        message: MessageId,
    },
    /// Show the newest messages: a detached window is revalidated, which
    /// replaces it with the newest page. A jump to a message not yet
    /// answered is dropped.
    JumpToPresent {
        /// The window.
        window: WindowKey,
    },
    /// Show `window` around `message` (section 4.8): answered with
    /// `DeltaKind::JumpTarget` after the rows. A window not open yet takes
    /// the jump when it opens; offline, the reconnect's revalidation reads
    /// around the message.
    JumpToMessage {
        /// The window.
        window: WindowKey,
        /// The message.
        message: owncord_proto::MessageId,
    },
    /// A frame of the call held here. The orchestrator queues one only for
    /// the call it holds, under its state lock, so it is ahead of that
    /// call's `voice_leave`. Written only to an open socket; otherwise
    /// dropped and counted, never queued (the engine announces again after
    /// a resume, section 9.4).
    VoiceFrame(VoiceFrame),
    /// The viewer's own status and, when set, custom status line (`""`
    /// clears it). Waits for the server's budget ([`crate::presence`]).
    SetPresence(crate::presence::PresenceChange),
    /// The user is away (no input for the auto-idle delay) or back: an
    /// Online becomes an automatic Idle, and only that Idle becomes Online
    /// again ([`crate::presence::PresenceOut::away`]).
    Away(bool),
    /// The game that runs on this device, `None` for none or while the user
    /// does not share it ([`crate::game::GameOut`]).
    Playing(Option<crate::game::PlayedGame>),
    /// The OS reports the network came back, or the user pressed Retry
    /// now: probe at once (section 4.5). A backoff wait ends at once; an
    /// announced restart or `SERVER_BUSY` wait does not.
    NetworkUp,
    /// The user confirmed the pending certificate: dial again.
    ResumeAfterCert,
    /// The user no longer trusts the certificate this connection was made
    /// with: it ends, and the next dial asks.
    CertForgotten,
    /// The user marked the server as read: every channel, no DM.
    MarkServerRead,
    /// Opens (or creates) the 1:1 DM with a user over REST, then reads the
    /// fresh DM list (a reopen sends the caller no frame). Answered with
    /// the DM once the list holds it.
    OpenDm {
        /// The other user.
        user: UserId,
        /// The DM, or why it could not be opened.
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    },
    /// Closes a 1:1 DM or leaves a group over REST; the server confirms
    /// with `dm_channel_close`.
    CloseDm {
        /// The DM.
        channel: ChannelId,
        /// Whether the server took it.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// Decides a waiting DM message request over REST. The request leaves
    /// the list when the server says yes; an accept also reads the DM list
    /// and answers the DM it opened. A 409 or 404 reads the inbox again.
    DmRequest {
        /// The request.
        id: DmRequestId,
        /// What to do with it.
        decision: crate::dm_api::RequestDecision,
        /// The DM an accept opened (`None` for the other decisions), or
        /// why the server refused.
        reply: dm_requests::DecisionReply,
    },
    /// A group DM route (see [`GroupDmOp`]). A reply that carries the
    /// summary is applied to the DM list at once, unless a close or a newer
    /// `dm_channel_open` for the group already arrived; one without (a
    /// `204`) leaves the list to the frame. Answered with the group.
    GroupDm {
        /// The route and its arguments.
        op: GroupDmOp,
        /// The group, or why the route failed.
        reply: oneshot::Sender<Result<ChannelId, crate::error::ApiError>>,
    },
    /// Saves the signed-in user's profile over REST. The session adds the
    /// user's own username (read from their member row) and answers when
    /// the server has. The new values reach the member row through the
    /// server's `user_update`.
    UpdateProfile {
        /// What to change.
        changes: crate::profile_api::ProfileChanges,
        /// Whether the server took it; [`crate::error::ApiError::Unavailable`]
        /// when the user's member row is not known yet.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// Reads the signed-in user's own note about `user`, or saves `text` as
    /// it; the reply is the stored note.
    Note {
        /// Whom the note is about.
        user: owncord_proto::UserId,
        /// The new text; `None` only reads.
        text: Option<String>,
        /// The stored note.
        reply: oneshot::Sender<Result<String, crate::error::ApiError>>,
    },
    /// One call of the privacy routes ([`crate::privacy_api`]); the reply
    /// answers when the server has.
    Privacy {
        /// What to ask.
        call: crate::privacy_api::PrivacyCall,
        /// The server's answer; [`crate::error::ApiError::Unavailable`]
        /// while the session ends.
        reply: oneshot::Sender<Result<crate::privacy_api::PrivacyReply, crate::error::ApiError>>,
    },
    /// The viewer agrees to view an age-restricted channel, or takes that
    /// back. The channel opens or closes once the server has answered.
    AgeConsent {
        /// The channel.
        channel: ChannelId,
        /// Agreed, or withdrawn.
        agreed: bool,
        /// The server's answer; [`crate::error::ApiError::Unavailable`]
        /// while the session ends, and when another device withdrew at the
        /// same moment.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// Changes the server's channels, for someone who manages them.
    ManageChannels {
        /// What to change.
        op: crate::channels_api::ChannelOp,
        /// The server's answer; [`crate::error::ApiError::Unavailable`]
        /// while the session ends.
        reply: oneshot::Sender<Result<(), crate::error::ApiError>>,
    },
    /// Edit, delete, react to or pin `message` in `channel` (see
    /// [`crate::actions`]).
    Act {
        /// The envelope id of the frame (unused for a pin, which is REST).
        request: RequestId,
        /// The message's channel or DM.
        channel: ChannelId,
        /// The message.
        message: owncord_proto::MessageId,
        /// What to do.
        action: MessageAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// A DM call or voice moderation command (see
    /// [`crate::actions::CallAction`]).
    CallAct {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to do.
        action: crate::actions::CallAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Whether the user is in the voice channel `channel` with nobody else.
    AloneIn {
        /// The voice channel.
        channel: ChannelId,
        /// The answer.
        reply: oneshot::Sender<bool>,
    },
    /// Posts, votes on or ends a poll.
    PollAct {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to do.
        action: crate::polls::PollAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// One step of forwarding a message.
    Forward {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to send.
        action: crate::ForwardAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// An id for a message the caller sends and retries itself.
    NewMessageId {
        /// The id; `None` when this device's clock is unusable.
        reply: oneshot::Sender<Option<owncord_proto::ClientMessageId>>,
    },
    /// Creates, changes, deletes or follows a thread.
    ThreadAct {
        /// The envelope id of the frame.
        request: RequestId,
        /// What to do.
        action: crate::threads::ThreadAction,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Creates a forum post.
    CreatePost {
        /// The envelope id of the frame.
        request: RequestId,
        /// The post.
        post: crate::forums::NewPost,
        /// What became of it.
        reply: crate::forums::PostReply,
    },
    /// Pins or unpins a channel or DM in the viewer's sidebar. The new
    /// list arrives as [`DeltaKind::SidebarPinsChanged`].
    SetSidebarPin {
        /// The envelope id of the frame.
        request: RequestId,
        /// The channel or DM.
        channel: ChannelId,
        /// Pin or unpin.
        pinned: bool,
        /// How it ended.
        reply: oneshot::Sender<ActionOutcome>,
    },
    /// Read a page of `channel`'s threads (REST); they join the known set.
    LoadThreads {
        /// The parent channel.
        channel: ChannelId,
        /// Open or archived, and the cursor.
        query: crate::history::ThreadQuery,
        /// The page.
        reply: thread_actions::ThreadsReply,
    },
    /// Read `thread` alone (REST); it joins the known set before the reply.
    LoadThread {
        /// The thread.
        thread: ChannelId,
        /// Whether it is known now, gone, or could not be read.
        reply: oneshot::Sender<crate::delta::JumpLanding>,
    },
    /// Read the pins of `channel` (REST), most recently pinned first.
    LoadPins {
        /// The channel or DM.
        channel: ChannelId,
        /// The pinned messages as rows.
        reply: oneshot::Sender<Result<Vec<Arc<MessageRow>>, crate::error::ApiError>>,
    },
    /// Read `message` of `channel` alone (REST).
    LoadMessage {
        /// The channel or DM.
        channel: ChannelId,
        /// The message.
        message: MessageId,
        /// The message as a row, `None` when it is not there.
        reply: oneshot::Sender<Result<Option<Arc<MessageRow>>, crate::error::ApiError>>,
    },
    /// Read who reacted to `message` with `emoji` (REST), oldest first.
    LoadReactionUsers {
        /// The channel or DM.
        channel: ChannelId,
        /// The message.
        message: MessageId,
        /// The emoji as the reaction carries it.
        emoji: String,
        /// The users.
        reply: oneshot::Sender<
            Result<Vec<owncord_proto::payloads::ReactionUser>, crate::error::ApiError>,
        >,
    },
    /// Graceful close (teardown step 3).
    Close {
        /// Answered when the socket is closed.
        reply: oneshot::Sender<()>,
    },
}

impl std::fmt::Debug for SessionCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Send { .. } => "Send",
            Self::SendSticker { .. } => "SendSticker",
            Self::FilesReady { .. } => "FilesReady",
            Self::FilesHeld { .. } => "FilesHeld",
            Self::Retry { .. } => "Retry",
            Self::Discard { .. } => "Discard",
            Self::MarkRead { .. } => "MarkRead",
            Self::Typing { .. } => "Typing",
            Self::ReadRequests => "ReadRequests",
            Self::Ping { .. } => "Ping",
            Self::VoiceJoin { .. } => "VoiceJoin",
            Self::VoiceLeave { .. } => "VoiceLeave",
            Self::VoiceResync => "VoiceResync",
            Self::LoadOlder { .. } => "LoadOlder",
            Self::LoadNewer { .. } => "LoadNewer",
            Self::ReleaseHistory { .. } => "ReleaseHistory",
            Self::JumpToPresent { .. } => "JumpToPresent",
            Self::Seen { .. } => "Seen",
            Self::JumpToMessage { .. } => "JumpToMessage",
            Self::VoiceFrame(_) => "VoiceFrame",
            Self::SetPresence(_) => "SetPresence",
            Self::Away(_) => "Away",
            Self::Playing(_) => "Playing",
            Self::NetworkUp => "NetworkUp",
            Self::ResumeAfterCert => "ResumeAfterCert",
            Self::CertForgotten => "CertForgotten",
            Self::MarkServerRead => "MarkServerRead",
            Self::OpenDm { .. } => "OpenDm",
            Self::CloseDm { .. } => "CloseDm",
            Self::GroupDm { .. } => "GroupDm",
            Self::DmRequest { .. } => "DmRequest",
            Self::UpdateProfile { .. } => "UpdateProfile",
            Self::Note { .. } => "Note",
            Self::Privacy { .. } => "Privacy",
            Self::AgeConsent { .. } => "AgeConsent",
            Self::ManageChannels { .. } => "ManageChannels",
            Self::Act { .. } => "Act",
            Self::LoadPins { .. } => "LoadPins",
            Self::LoadMessage { .. } => "LoadMessage",
            Self::LoadReactionUsers { .. } => "LoadReactionUsers",
            Self::CallAct { .. } => "CallAct",
            Self::AloneIn { .. } => "AloneIn",
            Self::PollAct { .. } => "PollAct",
            Self::Forward { .. } => "Forward",
            Self::NewMessageId { .. } => "NewMessageId",
            Self::ThreadAct { .. } => "ThreadAct",
            Self::CreatePost { .. } => "CreatePost",
            Self::SetSidebarPin { .. } => "SetSidebarPin",
            Self::LoadThreads { .. } => "LoadThreads",
            Self::LoadThread { .. } => "LoadThread",
            Self::Close { .. } => "Close",
        };
        f.write_str(name)
    }
}

/// One group DM route with its arguments (api.md "Group DMs").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupDmOp {
    /// `POST /dms/group`.
    Create {
        /// 2 to 9 other users.
        recipients: Vec<UserId>,
        /// The name, or `""`.
        name: String,
    },
    /// `PATCH /dms/{id}`.
    Rename {
        /// The group.
        channel: ChannelId,
        /// The new name; `""` clears it.
        name: String,
    },
    /// `POST /dms/{id}/members`.
    AddMembers {
        /// The group.
        channel: ChannelId,
        /// 1 to 9 users.
        users: Vec<UserId>,
    },
    /// `DELETE /dms/{id}/members/{user}` (owner only).
    RemoveMember {
        /// The group.
        channel: ChannelId,
        /// The member to remove.
        user: UserId,
    },
    /// `PUT /dms/{id}/owner` (owner only).
    TransferOwner {
        /// The group.
        channel: ChannelId,
        /// The new owner, a member.
        user: UserId,
    },
    /// `DELETE /dms/{id}/icon`.
    RemoveIcon {
        /// The group.
        channel: ChannelId,
    },
}
