//! What a session is started with, and the running session its owner holds.

use crate::accumulator::DeltaSink;
use crate::asset_api::AssetSource;
use crate::dm_api::DmSource;
use crate::history::HistorySource;
use crate::session::failure::FailureWatch;
use crate::session::{
    AlertSink, AttemptId, COMMAND_QUEUE, ConnectionState, Connector, KILL_GRACE, SessionCommand,
    SessionConfig, SessionCounters, SessionExit, SessionHandle, Task, VisiblePanes, VoiceSignal,
    WallClock,
};
use owncord_proto::SessionId;
use secrecy::SecretString;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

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
    /// Voice signals to the orchestrator (capacity [`VOICE_QUEUE`](super::VOICE_QUEUE)).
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
        let watch = FailureWatch::new(state_tx.clone());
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
