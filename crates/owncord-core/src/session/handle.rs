//! Starting a session and the handle that queues commands to it.

use std::sync::Arc;
use std::time::Duration;

use owncord_proto::{ChannelId, ClientMessageId, DmRequestId, RequestId, SessionId, UserId};
use secrecy::SecretString;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{
    AttemptId, COMMAND_QUEUE, ConnectionState, GroupDmOp, KILL_GRACE, SessionCommand,
    SessionCounters, SessionExit, Task, VoiceSignal,
};
use crate::accumulator::DeltaSink;
use crate::alerts::AlertSink;
use crate::asset_api::AssetSource;
use crate::connection::{Connector, SessionConfig, WallClock};
use crate::dm_api::DmSource;
use crate::error::{Busy, TerminalReason};
use crate::history::HistorySource;
use crate::outbox::{Delivery, OutboxError, ReplyTo};
use crate::subscriptions::VisiblePanes;

/// Everything a session needs.
pub struct SessionParams {
    /// The sign-in.
    pub session_id: SessionId,
    /// Session token (KEY-5).
    pub token: SecretString,
    /// This device's voice identity key (section 4.5 step 2).
    pub identity_public_key: Option<String>,
    /// Timings.
    pub config: SessionConfig,
    /// Dials the socket.
    pub connector: Arc<dyn Connector>,
    /// Reads history for revalidation.
    pub history: Arc<dyn HistorySource>,
    /// The DM routes.
    pub dms: Arc<dyn DmSource>,
    /// The custom emoji and sticker lists, read at each `ready`.
    pub assets: Arc<dyn AssetSource>,
    /// The profile route.
    pub profile_source: Arc<dyn crate::profile_api::ProfileSource>,
    /// The privacy routes.
    pub privacy_source: Arc<dyn crate::privacy_api::PrivacySource>,
    /// The channel routes.
    pub channels_source: Arc<dyn crate::channels_api::ChannelsSource>,
    /// The warm start: shown first, saved while the session runs (D-194).
    /// `None` keeps nothing on disk.
    pub warm: Option<crate::warm::Warm>,
    /// Messages the last run left unsent, and where the outbox is kept.
    /// `None` keeps nothing on disk.
    pub unsent: Option<crate::outbox::Unsent>,
    /// Wall clock (wake detection, `client_message_id` time).
    pub clock: Arc<dyn WallClock>,
    /// Receives delta groups; never blocks.
    pub sink: Arc<dyn DeltaSink>,
    /// Receives alert inputs for notifications; never blocks.
    pub alerts: Option<Arc<dyn AlertSink>>,
    /// Voice signals to the orchestrator (capacity [`VOICE_QUEUE`]).
    pub voice: mpsc::Sender<VoiceSignal>,
    /// The visible panes.
    pub panes: watch::Receiver<VisiblePanes>,
    /// A first sign-in: the 20 s / 70 s first-auth deadline applies.
    pub first_sign_in: bool,
    /// A `voice_leave` owed from an earlier session of this profile.
    pub leave_owed: bool,
    /// Seed for jitter (tests); `None` seeds from the OS.
    pub rng_seed: Option<u64>,
    /// Parent token (the client's root token).
    pub parent: CancellationToken,
}

impl std::fmt::Debug for SessionParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionParams")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

/// A cheap handle for commands. Every method is a bounded `try_send` that
/// answers at once (section 3.2).
#[derive(Debug, Clone)]
pub struct SessionHandle {
    id: SessionId,
    commands: mpsc::Sender<SessionCommand>,
    state: watch::Receiver<ConnectionState>,
    counters: Arc<SessionCounters>,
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

/// A running session. Dropping it aborts the task; [`ServerSession::finish`]
/// closes it gracefully and joins it.
#[derive(Debug)]
pub struct ServerSession {
    handle: SessionHandle,
    stop: CancellationToken,
    /// Fired at the graceful deadline: the task aborts and joins every
    /// task it owns, then ends.
    kill: CancellationToken,
    task: Option<tokio::task::JoinHandle<SessionExit>>,
}

/// Shows the session as ended when its task panics: nobody waits for the
/// task before teardown, so its last state would stay on screen.
struct FailureWatch(watch::Sender<ConnectionState>);

impl Drop for FailureWatch {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0
                .send_replace(ConnectionState::Terminal(TerminalReason::Failed));
        }
    }
}

impl Drop for ServerSession {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

impl ServerSession {
    /// Starts the session task. It dials at once.
    pub fn spawn(params: SessionParams) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE);
        let (state_tx, state_rx) = watch::channel(ConnectionState::Connecting {
            attempt: AttemptId(0),
        });
        let stop = params.parent.child_token();
        let counters = Arc::new(SessionCounters::default());
        let handle = SessionHandle {
            id: params.session_id,
            commands: cmd_tx,
            state: state_rx,
            counters: Arc::clone(&counters),
        };
        let kill = CancellationToken::new();
        let watch = FailureWatch(state_tx.clone());
        let task = Task::new(
            params,
            cmd_rx,
            state_tx,
            stop.clone(),
            kill.clone(),
            counters,
        );
        Self {
            handle,
            stop,
            kill,
            task: Some(tokio::spawn(async move {
                let _watch = watch;
                task.run().await
            })),
        }
    }

    /// A command handle.
    pub fn handle(&self) -> SessionHandle {
        self.handle.clone()
    }

    /// The session id.
    pub fn id(&self) -> SessionId {
        self.handle.id
    }

    /// Teardown step 1 (synchronous): stops processing and reconnecting.
    /// The socket stays open for a final `voice_leave` and the graceful
    /// close of [`ServerSession::finish`].
    pub fn begin_teardown(&self) {
        self.stop.cancel();
    }

    /// Teardown step 3: graceful close within `deadline`. At the deadline
    /// the task aborts and joins every task it owns (within a short grace)
    /// before this returns.
    pub async fn finish(mut self, deadline: Duration) -> SessionExit {
        let until = Instant::now() + deadline;
        self.stop.cancel();
        let (reply, _done) = oneshot::channel();
        // `Close` is delivered even when the command queue is full: the
        // task keeps draining commands until it arrives.
        if let Err(TrySendError::Full(close)) = self
            .handle
            .commands
            .try_send(SessionCommand::Close { reply })
        {
            let _ = tokio::time::timeout_at(until, self.handle.commands.send(close)).await;
        }
        let Some(mut task) = self.task.take() else {
            return SessionExit::default();
        };
        let aborted = SessionExit {
            aborted: true,
            ..SessionExit::default()
        };
        match tokio::time::timeout_at(until, &mut task).await {
            Ok(Ok(exit)) => exit,
            Ok(Err(_)) => aborted,
            Err(_) => {
                self.kill.cancel();
                match tokio::time::timeout(KILL_GRACE, &mut task).await {
                    Ok(Ok(exit)) => SessionExit {
                        aborted: true,
                        ..exit
                    },
                    Ok(Err(_)) => aborted,
                    Err(_) => {
                        // Last resort: dropping the task drops its JoinSets,
                        // which aborts their tasks.
                        task.abort();
                        let _ = task.await;
                        aborted
                    }
                }
            }
        }
    }
}
