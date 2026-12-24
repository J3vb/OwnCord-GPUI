//! The connection test (UI-43): six steps, one after the other, each
//! started by the user's one click. It joins no call: the voice steps look
//! at the call the user is in, if any.
//!
//! The steps, their order and limits follow J3vb/OwnCord
//! `Client/src/features/connection/connectionDiagnostics.ts` (AGPL-3.0).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use owncord_proto::SessionId;
use owncord_transport::{Transport, TransportError};
use owncord_voice_api::{DeviceId, EngineState};
use secrecy::SecretString;
use serde::Serialize;
use tokio::sync::watch;

use crate::account::BoxFuture;
use crate::client::ClientHandle;
use crate::voice::CallStatus;

/// How long one step about the server may take.
const SERVER_WAIT: Duration = Duration::from_secs(8);
/// How long the server has to answer on the live connection.
const PING_WAIT: Duration = Duration::from_secs(5);
/// How long opening and hearing a microphone may take.
const MICROPHONE_WAIT: Duration = Duration::from_secs(12);
/// How long sound and video from the call are waited for: two of the
/// engine's statistics, two seconds apart, and some room.
const MEDIA_WAIT: Duration = Duration::from_secs(6);

/// A step of the test, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TestStage {
    /// The server answers.
    Server,
    /// It takes the user's sign-in.
    SignIn,
    /// The live message connection answers.
    Messages,
    /// The microphone sends sound.
    Microphone,
    /// The current call is connected.
    Voice,
    /// Sound and video from the others in the call arrive.
    Media,
}

impl TestStage {
    /// Every step, in order.
    pub const ALL: [Self; 6] = [
        Self::Server,
        Self::SignIn,
        Self::Messages,
        Self::Microphone,
        Self::Voice,
        Self::Media,
    ];
}

/// How a step went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StageStatus {
    /// It runs now.
    Running,
    /// It works.
    Passed,
    /// It does not work.
    Failed,
    /// There was nothing to test.
    NotTested,
}

/// What a step found; the words are the UI's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StageDetail {
    /// Running.
    Checking,
    /// Running: waiting for sound and video from the call.
    Listening,
    /// The server answered.
    ServerReached,
    /// No server is open.
    NoServer,
    /// The server did not answer in time.
    ServerTimeout,
    /// The connection to the server was refused or broken.
    ServerRefused,
    /// The server knows the user.
    SignInAccepted,
    /// The server did not take the user's sign-in, or gave no answer.
    SignInRefused,
    /// Nobody is signed in.
    SignInFirst,
    /// The live connection answered.
    MessagesAnswered,
    /// It did not answer.
    MessagesSilent,
    /// The microphone sends sound.
    MicrophoneHeard,
    /// The chosen microphone is gone; the default one sends sound.
    MicrophoneDefaultHeard,
    /// It opened but sent no sound.
    MicrophoneSilent,
    /// There is none.
    MicrophoneMissing,
    /// It did not open.
    MicrophoneFailed,
    /// The system keeps it away from the app.
    MicrophoneRefused,
    /// It took too long.
    MicrophoneTimeout,
    /// A call uses it now.
    MicrophoneInCall,
    /// The user left it out.
    MicrophoneSkipped,
    /// The current call is connected.
    VoiceConnected,
    /// The user is in a call that is not connected.
    VoiceDisconnected,
    /// The user is in no call.
    VoiceNoCall,
    /// Sound arrived, and no video.
    MediaHeard,
    /// Video arrived, and no sound.
    MediaSeen,
    /// Both arrived.
    MediaHeardAndSeen,
    /// None arrived; nobody may have spoken.
    MediaQuiet,
    /// The call ended or changed meanwhile.
    MediaCallChanged,
    /// The user is in no call.
    MediaNoCall,
    /// The call has to connect first.
    MediaNoVoice,
}

/// One step's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct StageResult {
    /// The step.
    pub stage: TestStage,
    /// How it went.
    pub status: StageStatus,
    /// What it found.
    pub detail: StageDetail,
}

/// Why a question to the server was not answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckFailed {
    /// No answer in time.
    Timeout,
    /// Anything else.
    Refused,
}

/// What the test asks of the server.
pub trait ServerChecks: Send + Sync + 'static {
    /// The server is there.
    fn health(&self) -> BoxFuture<'_, Result<(), CheckFailed>>;
    /// It knows the signed-in user.
    fn signed_in(&self) -> BoxFuture<'_, Result<(), CheckFailed>>;
    /// The live connection answers.
    fn live(&self) -> BoxFuture<'_, bool>;
}

/// What a look at the microphone found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicrophoneFound {
    /// It sends sound.
    Heard {
        /// The chosen one is gone; the default was used.
        default_instead: bool,
    },
    /// It opened but sent nothing.
    Silent,
    /// There is none.
    Missing,
    /// It did not open.
    Failed,
    /// The system keeps it away from the app.
    Refused,
}

/// Opens the microphone for a moment. Implemented over the voice crate by
/// the app.
pub trait MicrophoneProbe: Send + Sync + 'static {
    /// Checks `chosen`, or the default one. Blocks for a few seconds, and
    /// closes the microphone soon after `stop` is set; the answer counts for
    /// nothing then.
    fn probe(&self, chosen: Option<&DeviceId>, stop: &AtomicBool) -> MicrophoneFound;
}

/// The checks over a session's transport and socket. Each connects anew:
/// the question is whether the server can be reached now.
pub(crate) struct SessionServer {
    pub(crate) client: ClientHandle,
    pub(crate) session: SessionId,
    pub(crate) transport: Arc<Transport>,
    pub(crate) token: SecretString,
}

fn failed(e: &TransportError) -> CheckFailed {
    match e {
        TransportError::Timeout(_) => CheckFailed::Timeout,
        _ => CheckFailed::Refused,
    }
}

impl ServerChecks for SessionServer {
    fn health(&self) -> BoxFuture<'_, Result<(), CheckFailed>> {
        Box::pin(async {
            match self.transport.get_alone("/api/v1/health", None, None).await {
                Ok(_) => Ok(()),
                Err(e) => Err(failed(&e)),
            }
        })
    }

    fn signed_in(&self) -> BoxFuture<'_, Result<(), CheckFailed>> {
        Box::pin(async {
            match (self.transport)
                .get_alone("/api/v1/auth/me", Some(&self.token), None)
                .await
            {
                Ok(_) => Ok(()),
                Err(e) => Err(failed(&e)),
            }
        })
    }

    fn live(&self) -> BoxFuture<'_, bool> {
        Box::pin(async {
            (self.client.ping(self.session, PING_WAIT).await).is_ok_and(|answered| answered)
        })
    }
}

/// Closes the microphone when the step ends in any way.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// One run of the test. Dropping [`Self::run`]'s future stops it and closes
/// the microphone.
pub struct ConnectionTest {
    server: Option<Arc<dyn ServerChecks>>,
    microphone: Option<Arc<dyn MicrophoneProbe>>,
    call: watch::Receiver<CallStatus>,
    chosen_input: Option<DeviceId>,
}

impl std::fmt::Debug for ConnectionTest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionTest").finish_non_exhaustive()
    }
}

type Found = (StageStatus, StageDetail);

impl ConnectionTest {
    /// A test against `server`, with the microphone `chosen_input`.
    #[must_use]
    pub fn new(
        server: Option<Arc<dyn ServerChecks>>,
        microphone: Option<Arc<dyn MicrophoneProbe>>,
        call: watch::Receiver<CallStatus>,
        chosen_input: Option<DeviceId>,
    ) -> Self {
        Self {
            server,
            microphone,
            call,
            chosen_input,
        }
    }

    /// Runs every step in order; `on` hears each when it starts and when it
    /// is done. A step that fails does not stop the ones after it.
    pub async fn run(self, on: impl Fn(StageResult)) {
        for stage in TestStage::ALL {
            let say = |(status, detail)| {
                on(StageResult {
                    stage,
                    status,
                    detail,
                });
            };
            say((
                StageStatus::Running,
                if stage == TestStage::Media {
                    StageDetail::Listening
                } else {
                    StageDetail::Checking
                },
            ));
            say(match stage {
                TestStage::Server => self.server().await,
                TestStage::SignIn => self.sign_in().await,
                TestStage::Messages => self.messages().await,
                TestStage::Microphone => self.microphone().await,
                TestStage::Voice => self.voice(),
                TestStage::Media => self.media().await,
            });
        }
    }

    async fn server(&self) -> Found {
        let Some(server) = &self.server else {
            return (StageStatus::NotTested, StageDetail::NoServer);
        };
        match tokio::time::timeout(SERVER_WAIT, server.health()).await {
            Ok(Ok(())) => (StageStatus::Passed, StageDetail::ServerReached),
            Ok(Err(CheckFailed::Refused)) => (StageStatus::Failed, StageDetail::ServerRefused),
            Ok(Err(CheckFailed::Timeout)) | Err(_) => {
                (StageStatus::Failed, StageDetail::ServerTimeout)
            }
        }
    }

    async fn sign_in(&self) -> Found {
        let Some(server) = &self.server else {
            return (StageStatus::NotTested, StageDetail::SignInFirst);
        };
        match tokio::time::timeout(SERVER_WAIT, server.signed_in()).await {
            Ok(Ok(())) => (StageStatus::Passed, StageDetail::SignInAccepted),
            _ => (StageStatus::Failed, StageDetail::SignInRefused),
        }
    }

    async fn messages(&self) -> Found {
        let Some(server) = &self.server else {
            return (StageStatus::NotTested, StageDetail::SignInFirst);
        };
        if server.live().await {
            (StageStatus::Passed, StageDetail::MessagesAnswered)
        } else {
            (StageStatus::Failed, StageDetail::MessagesSilent)
        }
    }

    async fn microphone(&self) -> Found {
        let Some(microphone) = self.microphone.clone() else {
            return (StageStatus::NotTested, StageDetail::MicrophoneSkipped);
        };
        // Opening it a second time could take it from the call.
        if *self.call.borrow() != CallStatus::Idle {
            return (StageStatus::NotTested, StageDetail::MicrophoneInCall);
        }
        let chosen = self.chosen_input.clone();
        let stop = StopOnDrop(Arc::default());
        let seen = Arc::clone(&stop.0);
        let probe = tokio::task::spawn_blocking(move || microphone.probe(chosen.as_ref(), &seen));
        let mut call = self.call.clone();
        let joined = async {
            if call.wait_for(|c| *c != CallStatus::Idle).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        let probed = tokio::select! {
            // The call needs it now.
            () = joined => return (StageStatus::NotTested, StageDetail::MicrophoneInCall),
            probed = tokio::time::timeout(MICROPHONE_WAIT, probe) => probed,
        };
        match probed {
            Err(_) => (StageStatus::Failed, StageDetail::MicrophoneTimeout),
            Ok(Err(_)) => (StageStatus::Failed, StageDetail::MicrophoneFailed),
            Ok(Ok(found)) => match found {
                MicrophoneFound::Heard {
                    default_instead: false,
                } => (StageStatus::Passed, StageDetail::MicrophoneHeard),
                MicrophoneFound::Heard {
                    default_instead: true,
                } => (StageStatus::Passed, StageDetail::MicrophoneDefaultHeard),
                MicrophoneFound::Silent => (StageStatus::Failed, StageDetail::MicrophoneSilent),
                MicrophoneFound::Missing => (StageStatus::Failed, StageDetail::MicrophoneMissing),
                MicrophoneFound::Failed => (StageStatus::Failed, StageDetail::MicrophoneFailed),
                MicrophoneFound::Refused => (StageStatus::Failed, StageDetail::MicrophoneRefused),
            },
        }
    }

    fn voice(&self) -> Found {
        match &*self.call.borrow() {
            CallStatus::Idle => (StageStatus::NotTested, StageDetail::VoiceNoCall),
            status if connected(status).is_some() => {
                (StageStatus::Passed, StageDetail::VoiceConnected)
            }
            _ => (StageStatus::Failed, StageDetail::VoiceDisconnected),
        }
    }

    async fn media(&self) -> Found {
        let mut call = self.call.clone();
        let before = call.borrow_and_update().clone();
        if before == CallStatus::Idle {
            return (StageStatus::NotTested, StageDetail::MediaNoCall);
        }
        let Some((owner, [heard_before, seen_before])) = connected(&before) else {
            return (StageStatus::NotTested, StageDetail::MediaNoVoice);
        };
        let mut arrived = [false; 2];
        // One that arrives says nothing about the other: both are waited for.
        let both = async {
            while arrived != [true; 2] {
                if call.changed().await.is_err() {
                    return false;
                }
                let state = connected(&call.borrow_and_update());
                let Some((_, [heard, seen])) = state.filter(|(o, _)| *o == owner) else {
                    return false;
                };
                arrived = [heard > heard_before, seen > seen_before];
            }
            true
        };
        if let Ok(false) = tokio::time::timeout(MEDIA_WAIT, both).await {
            return (StageStatus::Failed, StageDetail::MediaCallChanged);
        }
        match arrived {
            [true, true] => (StageStatus::Passed, StageDetail::MediaHeardAndSeen),
            [true, false] => (StageStatus::Passed, StageDetail::MediaHeard),
            [false, true] => (StageStatus::Passed, StageDetail::MediaSeen),
            [false, false] => (StageStatus::NotTested, StageDetail::MediaQuiet),
        }
    }
}

/// The connected call and how often sound and video of others arrived in it.
fn connected(status: &CallStatus) -> Option<(owncord_voice_api::VoiceOwner, [u32; 2])> {
    match status {
        CallStatus::Held { owner, media, .. }
            if matches!(media.state, Some(EngineState::Connected { .. })) =>
        {
            Some((*owner, [media.heard, media.seen]))
        }
        _ => None,
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Mutex;

    use owncord_proto::{ChannelId, RequestId};
    use owncord_voice_api::{JoinAttempt, VoiceOwner};

    use super::*;
    use crate::voice::CallMedia;

    struct Fake {
        health: Result<(), CheckFailed>,
        signed_in: Result<(), CheckFailed>,
        live: bool,
    }

    impl ServerChecks for Fake {
        fn health(&self) -> BoxFuture<'_, Result<(), CheckFailed>> {
            Box::pin(async { self.health })
        }
        fn signed_in(&self) -> BoxFuture<'_, Result<(), CheckFailed>> {
            Box::pin(async { self.signed_in })
        }
        fn live(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { self.live })
        }
    }

    struct Mic(MicrophoneFound);

    impl MicrophoneProbe for Mic {
        fn probe(&self, chosen: Option<&DeviceId>, _: &AtomicBool) -> MicrophoneFound {
            assert_eq!(chosen.map(|d| &*d.0), Some("headset"));
            self.0
        }
    }

    fn server(health: Result<(), CheckFailed>, live: bool) -> Option<Arc<dyn ServerChecks>> {
        Some(Arc::new(Fake {
            health,
            signed_in: health,
            live,
        }))
    }

    fn mic(found: MicrophoneFound) -> Option<Arc<dyn MicrophoneProbe>> {
        Some(Arc::new(Mic(found)))
    }

    fn held(attempt: u64, state: EngineState, heard: u32) -> CallStatus {
        CallStatus::Held {
            owner: VoiceOwner {
                session_id: SessionId::new(1).unwrap(),
                channel: ChannelId::new(7).unwrap(),
                join_attempt: JoinAttempt(attempt),
                request_id: RequestId::from_random_bytes([0; 16]),
            },
            media: CallMedia {
                state: Some(state),
                heard,
                ..CallMedia::default()
            },
            moved: false,
        }
    }

    const IN: EngineState = EngineState::Connected { secured: true };

    async fn run(
        server: Option<Arc<dyn ServerChecks>>,
        mic: Option<Arc<dyn MicrophoneProbe>>,
        call: watch::Receiver<CallStatus>,
    ) -> Vec<StageResult> {
        let got = Mutex::new(Vec::new());
        let chosen = Some(DeviceId(Arc::from("headset")));
        ConnectionTest::new(server, mic, call, chosen)
            .run(|r| got.lock().unwrap().push(r))
            .await;
        let got = got.into_inner().unwrap();
        // Each step says that it runs, then how it went, in order.
        assert_eq!(got.len(), TestStage::ALL.len() * 2);
        for (pair, stage) in got.chunks(2).zip(TestStage::ALL) {
            assert_eq!(pair[0].status, StageStatus::Running);
            assert!(pair.iter().all(|r| r.stage == stage));
        }
        got.into_iter().skip(1).step_by(2).collect()
    }

    fn details(results: &[StageResult]) -> Vec<StageDetail> {
        results.iter().map(|r| r.detail).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn everything_outside_a_call_works() {
        let (_tx, call) = watch::channel(CallStatus::Idle);
        let heard = MicrophoneFound::Heard {
            default_instead: false,
        };
        let got = run(server(Ok(()), true), mic(heard), call).await;
        assert_eq!(
            details(&got),
            [
                StageDetail::ServerReached,
                StageDetail::SignInAccepted,
                StageDetail::MessagesAnswered,
                StageDetail::MicrophoneHeard,
                StageDetail::VoiceNoCall,
                StageDetail::MediaNoCall,
            ]
        );
        assert_eq!(got[3].status, StageStatus::Passed);
        assert_eq!(got[4].status, StageStatus::NotTested);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_step_does_not_stop_the_others() {
        let (_tx, call) = watch::channel(held(1, EngineState::Reconnecting, 0));
        let got = run(
            server(Err(CheckFailed::Timeout), false),
            mic(MicrophoneFound::Missing),
            call,
        )
        .await;
        assert_eq!(
            details(&got),
            [
                StageDetail::ServerTimeout,
                StageDetail::SignInRefused,
                StageDetail::MessagesSilent,
                StageDetail::MicrophoneInCall,
                StageDetail::VoiceDisconnected,
                StageDetail::MediaNoVoice,
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_microphone_kept_away_from_the_app_is_told_as_that() {
        let (_tx, call) = watch::channel(CallStatus::Idle);
        let got = run(None, mic(MicrophoneFound::Refused), call).await;
        assert_eq!(got[3].detail, StageDetail::MicrophoneRefused);
        assert_eq!(got[3].status, StageStatus::Failed);
    }

    /// A microphone that stays silent until it is told to stop.
    struct Quiet(std::sync::mpsc::SyncSender<()>);

    impl MicrophoneProbe for Quiet {
        fn probe(&self, _: Option<&DeviceId>, stop: &AtomicBool) -> MicrophoneFound {
            while !stop.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            let _ = self.0.try_send(());
            MicrophoneFound::Silent
        }
    }

    // Edge case: a call starts while the microphone is open for the test.
    #[tokio::test]
    async fn a_call_that_starts_takes_the_microphone_from_the_test() {
        let (tx, call) = watch::channel(CallStatus::Idle);
        let (closed, was_closed) = std::sync::mpsc::sync_channel(1);
        let join = async {
            tokio::task::yield_now().await;
            tx.send_replace(held(1, EngineState::Reconnecting, 0));
        };
        let test = run(None, Some(Arc::new(Quiet(closed))), call);
        let (got, ()) = tokio::join!(test, join);
        assert_eq!(got[3].detail, StageDetail::MicrophoneInCall);
        assert_eq!(got[3].status, StageStatus::NotTested);
        let wait = Duration::from_secs(10);
        assert!(was_closed.recv_timeout(wait).is_ok(), "it is closed");
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_to_test_is_said_and_is_no_failure() {
        let (_tx, call) = watch::channel(CallStatus::Idle);
        let got = run(None, None, call).await;
        assert!(got.iter().all(|r| r.status == StageStatus::NotTested));
        assert_eq!(got[0].detail, StageDetail::NoServer);
        assert_eq!(got[3].detail, StageDetail::MicrophoneSkipped);
    }

    #[tokio::test(start_paused = true)]
    async fn media_waits_for_new_sound_in_the_same_call() {
        let (tx, call) = watch::channel(held(1, IN, 5));
        let later = |status| {
            let tx = tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                tx.send_replace(status);
            })
        };
        // The sound counted before the test started proves nothing.
        let got = run(None, None, call.clone()).await;
        assert_eq!(got[4].detail, StageDetail::VoiceConnected);
        assert_eq!(got[5].detail, StageDetail::MediaQuiet);
        assert_eq!(got[5].status, StageStatus::NotTested);

        later(held(1, IN, 6));
        let got = run(None, None, call.clone()).await;
        assert_eq!(got[5].detail, StageDetail::MediaHeard);

        // Another call's sound is not this one's.
        later(held(2, IN, 9));
        let got = run(None, None, call).await;
        assert_eq!(got[5].detail, StageDetail::MediaCallChanged);
        assert_eq!(got[5].status, StageStatus::Failed);
    }

    /// A call with sound can have a black screen, so each is named; what one
    /// of them says does not stand for the other.
    #[tokio::test(start_paused = true)]
    async fn sound_and_video_are_told_apart() {
        let with = |heard, seen| match held(1, IN, heard) {
            CallStatus::Held {
                owner,
                media,
                moved,
            } => CallStatus::Held {
                owner,
                media: CallMedia { seen, ..media },
                moved,
            },
            other => other,
        };
        for (steps, detail) in [
            (vec![with(6, 5)], StageDetail::MediaHeard),
            (vec![with(5, 6)], StageDetail::MediaSeen),
            (vec![with(6, 5), with(6, 6)], StageDetail::MediaHeardAndSeen),
        ] {
            let (tx, call) = watch::channel(with(5, 5));
            let test = run(None, None, call);
            let arrives = async {
                for step in steps {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    tx.send_replace(step);
                }
                // The call goes on.
                std::future::pending::<()>().await;
            };
            let got = tokio::select! {
                got = test => got,
                () = arrives => unreachable!(),
            };
            assert_eq!(got[5].detail, detail);
            assert_eq!(got[5].status, StageStatus::Passed);
        }
    }
}
