//! The handle that queues commands to a session, and what a send gives back.

use super::{ConnectionState, GroupDmOp, SessionCommand, SessionCounters};
use crate::error::Busy;
use crate::outbox::{Delivery, OutboxError, ReplyTo};
use owncord_proto::{ChannelId, ClientMessageId, DmRequestId, RequestId, SessionId, UserId};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};

/// A cheap handle for commands. Every method is a bounded `try_send` that
/// answers at once (section 3.2).
#[derive(Debug, Clone)]
pub struct SessionHandle {
    pub(super) id: SessionId,
    pub(super) commands: mpsc::Sender<SessionCommand>,
    pub(super) state: watch::Receiver<ConnectionState>,
    pub(super) counters: Arc<SessionCounters>,
}

/// Room reserved in a session's command queue: each [`CommandRoom::send`]
/// uses one reserved place. Places not used are given back on drop.
pub struct CommandRoom<'a>(mpsc::PermitIterator<'a, SessionCommand>);

impl std::fmt::Debug for CommandRoom<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandRoom")
            .field("left", &self.0.len())
            .finish()
    }
}

impl CommandRoom<'_> {
    /// Queues `cmd` in a reserved place.
    ///
    /// # Errors
    ///
    /// [`Busy`] when every reserved place is used.
    pub fn send(&mut self, cmd: SessionCommand) -> Result<(), Busy> {
        let permit = self.0.next().ok_or(Busy)?;
        permit.send(cmd);
        Ok(())
    }
}

/// Places in the queue of [`HeldFiles::settled`]. After a
/// [`Delivery::Lapsed`] the next one needs a new release, or is the end, so
/// two never wait behind another.
pub(super) const DELIVERY_QUEUE: usize = 2;

/// The files of a message sent while they upload.
#[derive(Debug)]
pub struct HeldFiles {
    /// What its row shows meanwhile.
    pub shown: Arc<[owncord_proto::payloads::Attachment]>,
    /// Told what becomes of the message (`DELIVERY_QUEUE` places); dropped
    /// with the session.
    pub settled: mpsc::Sender<Delivery>,
}

/// A queued send: its correlation id and the outbox's answer.
#[derive(Debug)]
pub struct SendTicket {
    /// The request id.
    pub request: RequestId,
    /// The minted `client_message_id`, or why the outbox refused it.
    pub result: oneshot::Receiver<Result<ClientMessageId, OutboxError>>,
}

pub(super) fn random_bytes() -> [u8; 16] {
    *uuid::Uuid::new_v4().as_bytes()
}

/// A fresh envelope id.
pub fn new_request_id() -> RequestId {
    RequestId::from_random_bytes(random_bytes())
}

impl SessionHandle {
    /// The session.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// The connection state.
    pub fn state(&self) -> watch::Receiver<ConnectionState> {
        self.state.clone()
    }

    /// The counters.
    pub fn counters(&self) -> &SessionCounters {
        &self.counters
    }

    /// Queues any command.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the queue is full or the session is gone.
    pub fn command(&self, cmd: SessionCommand) -> Result<(), Busy> {
        self.commands.try_send(cmd).map_err(|_| Busy)
    }

    /// Reserves `n` places in the command queue, so the next `n` sends
    /// through the returned room are never refused.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the queue has fewer than `n` free places or the
    /// session is gone; nothing is reserved then.
    pub fn reserve(&self, n: usize) -> Result<CommandRoom<'_>, Busy> {
        self.commands
            .try_reserve_many(n)
            .map(CommandRoom)
            .map_err(|_| Busy)
    }

    /// Sends a chat message.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_message(&self, channel: ChannelId, content: String) -> Result<SendTicket, Busy> {
        self.send_reply(channel, content, None)
    }

    /// Sends a chat message that may reply to another.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_reply(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
    ) -> Result<SendTicket, Busy> {
        self.send(channel, content, replying, None)
    }

    /// Sends a chat message with files that are still uploading: its row
    /// shows at once, its frame goes out after
    /// [`SessionCommand::FilesReady`]. The receiver answers when the message
    /// is stored or discarded, and before that each time it needs new
    /// uploads ([`Delivery::Lapsed`]).
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_with_files(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
        shown: Arc<[owncord_proto::payloads::Attachment]>,
    ) -> Result<(SendTicket, mpsc::Receiver<Delivery>), Busy> {
        let (settled, delivery) = mpsc::channel(DELIVERY_QUEUE);
        let files = Some(HeldFiles { shown, settled });
        Ok((self.send(channel, content, replying, files)?, delivery))
    }

    /// Sends a custom sticker of the server, which may reply to a message.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn send_sticker(
        &self,
        channel: ChannelId,
        sticker: owncord_proto::payloads::MessageSticker,
        replying: Option<ReplyTo>,
    ) -> Result<SendTicket, Busy> {
        let request = new_request_id();
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::SendSticker {
            request,
            channel,
            sticker,
            replying,
            reply,
        })?;
        Ok(SendTicket { request, result })
    }

    pub(super) fn send(
        &self,
        channel: ChannelId,
        content: String,
        replying: Option<ReplyTo>,
        files: Option<HeldFiles>,
    ) -> Result<SendTicket, Busy> {
        let request = new_request_id();
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::Send {
            request,
            channel,
            content,
            replying,
            files,
            reply,
        })?;
        Ok(SendTicket { request, result })
    }

    /// Opens (or creates) the 1:1 DM with `user`; the receiver answers with
    /// the DM once the session's DM list holds it.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn open_dm(
        &self,
        user: UserId,
    ) -> Result<oneshot::Receiver<Result<ChannelId, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::OpenDm { user, reply })?;
        Ok(result)
    }

    /// Closes a 1:1 DM or leaves a group; the DM leaves the list when the
    /// server's `dm_channel_close` arrives.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn close_dm(
        &self,
        channel: ChannelId,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::CloseDm { channel, reply })?;
        Ok(result)
    }

    /// Decides a waiting message request; the receiver answers with the DM
    /// an accept opened (`None` for ignore, delete and block, and for an
    /// accept whose DM could not be read yet) once the server has taken it.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn decide_request(
        &self,
        id: DmRequestId,
        decision: crate::dm_api::RequestDecision,
    ) -> Result<oneshot::Receiver<Result<Option<ChannelId>, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::DmRequest {
            id,
            decision,
            reply,
        })?;
        Ok(result)
    }

    /// Saves the signed-in user's profile; the receiver answers when the
    /// server has. The new values arrive as `user_update`.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn update_profile(
        &self,
        changes: crate::profile_api::ProfileChanges,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::UpdateProfile { changes, reply })?;
        Ok(result)
    }

    /// Reads the user's own note about `user`, or saves `text` as it; the
    /// receiver answers the stored note.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn note(
        &self,
        user: owncord_proto::UserId,
        text: Option<String>,
    ) -> Result<oneshot::Receiver<Result<String, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::Note { user, text, reply })?;
        Ok(result)
    }

    /// Makes one call of the privacy routes; the receiver answers when the
    /// server has.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn privacy(
        &self,
        call: crate::privacy_api::PrivacyCall,
    ) -> Result<
        oneshot::Receiver<Result<crate::privacy_api::PrivacyReply, crate::error::ApiError>>,
        Busy,
    > {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::Privacy { call, reply })?;
        Ok(result)
    }

    /// Tells the server the viewer agrees to view age-restricted `channel`
    /// (or takes that back); the receiver answers when the server has.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::AgeConsent {
            channel,
            agreed,
            reply,
        })?;
        Ok(result)
    }

    /// Changes the server's channels; the receiver answers when the server
    /// has.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn manage_channels(
        &self,
        op: crate::channels_api::ChannelOp,
    ) -> Result<oneshot::Receiver<Result<(), crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::ManageChannels { op, reply })?;
        Ok(result)
    }

    /// Runs a group DM route; the receiver answers with the group (the new
    /// one for a create) once the route succeeded.
    ///
    /// # Errors
    ///
    /// [`Busy`] when the command queue is full.
    pub fn group_dm(
        &self,
        op: GroupDmOp,
    ) -> Result<oneshot::Receiver<Result<ChannelId, crate::error::ApiError>>, Busy> {
        let (reply, result) = oneshot::channel();
        self.command(SessionCommand::GroupDm { op, reply })?;
        Ok(result)
    }
}
