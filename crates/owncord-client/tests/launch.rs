//! Signing in at launch: a server that keeps the app waiting does not hold
//! up what was kept of it, and one that refuses the kept sign-in afterwards
//! gets the saved password, once.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::flow::{
    Connected, FlowError, Removed, Retry, SavedPassword, ServerHealth, SignInFlow, SignInSteps,
    SignIns, Step, StepFuture, Target,
};
use owncord_client::profiles::ProfileStore;
use owncord_client::signin::{RegisterStep, Registration, SignInStep, SignedIn, TotpChallenge};
use owncord_client::types::{ConnectionState, DeltaKind, FailureKind, TerminalReason};
use owncord_client::{Client, ClientHandle, ClientTimings, ConnectParams};
use owncord_proto::payloads::ServerInfo;
use owncord_proto::{RestErrorCode, SessionId, UserId};
use owncord_testserver::{FakeServer, MemConnector, pending_cert};
use owncord_transport::{PendingCert, TransportError};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::{ExposeSecret as _, SecretString};
use tokio::sync::oneshot;
use tokio::time::Instant;

/// How long the server and the keychain of these tests take.
const SLOW: Duration = Duration::from_secs(5);

/// What the server says to the saved password.
#[derive(Default)]
enum Password {
    #[default]
    Right,
    Wrong,
    /// It shows another certificate than the pinned one.
    OtherCertificate,
}

/// A flow whose server says nothing about a kept session for [`SLOW`].
struct Slow {
    flow: SignInFlow,
    /// A session was kept. The server refuses it.
    token: bool,
    /// What the keychain takes to open.
    keychain: Duration,
    password: Password,
    passwords: AtomicU32,
    /// The password step waits until its sender goes.
    held: Mutex<Option<oneshot::Receiver<()>>>,
    /// Tokens of sign-ins that were given up.
    ended: Mutex<Vec<String>>,
    /// The sessions are real ones, to this server.
    server: Option<FakeServer>,
    /// The sessions that started.
    started: Mutex<Vec<SessionId>>,
    /// The keychain holds a sign-in.
    saved: AtomicBool,
    /// The next start of a session waits here until the sender goes. Sent to,
    /// the session before it still ends.
    gate: Mutex<Option<(Gate, oneshot::Receiver<()>)>>,
}

/// Where the start of a session can be held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gate {
    /// Before it, while the user can still cancel.
    Ready,
    /// Once it runs, before it is noted.
    Started,
}

impl Slow {
    /// Holds the start of the next session at `gate`.
    fn hold(&self, gate: Gate) -> oneshot::Sender<()> {
        let (release, held) = oneshot::channel();
        *self.gate.lock().unwrap() = Some((gate, held));
        release
    }

    /// Waits at `gate` when it is held; `false` when the session before still
    /// ends.
    async fn pass(&self, gate: Gate) -> bool {
        let held = self.gate.lock().unwrap().take_if(|(g, _)| *g == gate);
        match held {
            Some((_, held)) => held.await.is_err(),
            None => true,
        }
    }
}

fn signed(unasked: bool) -> SignedIn {
    SignedIn {
        token: SecretString::from(if unasked { "kept" } else { "fresh" }),
        user: None,
        recovery_codes_remaining: None,
        kept: unasked,
        unasked,
    }
}

impl SignInSteps for Slow {
    fn target(&self, address: &str) -> Result<Target, FlowError> {
        self.flow.target(address)
    }
    fn kept_session<'a>(
        &'a self,
        _: &'a Target,
        _: UserId,
        _: bool,
    ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>> {
        Box::pin(async {
            tokio::time::sleep(SLOW).await;
            Ok(None)
        })
    }
    fn unasked_session<'a>(
        &'a self,
        _: &'a Target,
        _: UserId,
        _: String,
    ) -> StepFuture<'a, Option<SignedIn>> {
        Box::pin(async { self.token.then(|| signed(true)) })
    }
    fn saved_password<'a>(&'a self, _: &'a str, _: UserId) -> StepFuture<'a, SavedPassword> {
        Box::pin(async { SavedPassword::Found(SecretString::from("saved")) })
    }
    fn password<'a>(
        &'a self,
        _: &'a Target,
        _: String,
        _: SecretString,
    ) -> StepFuture<'a, Result<SignInStep, FlowError>> {
        self.passwords.fetch_add(1, Ordering::SeqCst);
        let held = self.held.lock().unwrap().take();
        Box::pin(async move {
            if let Some(held) = held {
                held.await.ok();
            }
            match self.password {
                Password::Right => Ok(SignInStep::SignedIn(signed(false))),
                Password::Wrong => Err(FlowError::from(TransportError::Http {
                    status: 401,
                    api_code: Some(RestErrorCode::Unauthorized),
                })),
                Password::OtherCertificate => Err(FlowError::Certificate(pending_cert(
                    "chat.example:443",
                    "aa:bb",
                    Some("cc:dd"),
                ))),
            }
        })
    }
    fn ready<'a>(
        &'a self,
        _: &'a ClientHandle,
        _: &'a Target,
        _: Option<UserId>,
    ) -> StepFuture<'a, bool> {
        Box::pin(async {
            tokio::time::sleep(self.keychain).await;
            self.pass(Gate::Ready).await
        })
    }
    fn connect<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        signed: SignedIn,
        _: bool,
    ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>> {
        Box::pin(async move {
            let session = match &self.server {
                Some(server) => {
                    let connector = Arc::new(MemConnector::new(server.clone()));
                    let params = ConnectParams::over_connector(
                        "chat.example#7".to_owned(),
                        connector,
                        server.history(),
                        signed.token.clone(),
                    );
                    match client.connect(params).await {
                        Ok(session) => session,
                        Err(e) => {
                            let error = e.into();
                            return Err(Box::new(Retry {
                                state: signed,
                                error,
                            }));
                        }
                    }
                }
                None => SessionId::new(1).unwrap(),
            };
            self.started.lock().unwrap().push(session);
            self.saved.store(true, Ordering::SeqCst);
            self.pass(Gate::Started).await;
            Ok(Connected {
                session,
                server: target.key().as_str().to_owned(),
                user: UserId::new(7),
                user_name: None,
                token_saved: false,
                has_keychain: true,
                last_channel: None,
                drafts: Vec::new(),
                unsent_trouble: None,
                waiting: signed.unasked,
            })
        })
    }

    // The rest is not part of a launch.
    fn register<'a>(
        &'a self,
        target: &'a Target,
        registration: Registration,
    ) -> StepFuture<'a, Result<RegisterStep, FlowError>> {
        SignInSteps::register(&self.flow, target, registration)
    }
    fn recover<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepFuture<'a, Result<SignedIn, FlowError>> {
        SignInSteps::recover(&self.flow, target, username, secret, new_password)
    }
    fn server_info<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<ServerInfo, FlowError>> {
        SignInSteps::server_info(&self.flow, target)
    }
    fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>> {
        SignInSteps::totp(&self.flow, challenge, code)
    }
    fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
        self.flow.trust(pending)
    }
    fn drop_held(&self, key: &str, user: UserId) {
        SignInSteps::drop_held(&self.flow, key, user);
    }
    fn remove_login<'a>(&'a self, _: &'a str, _: UserId, _: bool) -> StepFuture<'a, Removed> {
        self.saved.store(false, Ordering::SeqCst);
        Box::pin(async { Removed::All })
    }
    fn keep_session<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        SignInSteps::keep_session(&self.flow, key, user)
    }
    fn end_run_sessions(&self) -> StepFuture<'_, ()> {
        SignInSteps::end_run_sessions(&self.flow)
    }
    fn end_session<'a>(&'a self, _: &'a Target, signed: SignedIn) -> StepFuture<'a, ()> {
        let token = signed.token.expose_secret().to_owned();
        self.ended.lock().unwrap().push(token);
        Box::pin(async {})
    }
    fn remove_sign_in<'a>(&'a self, _: &'a str, _: UserId) -> StepFuture<'a, Removed> {
        self.saved.store(false, Ordering::SeqCst);
        Box::pin(async { Removed::All })
    }
    fn forget_accounts<'a>(&'a self, _: &'a str, _: &'a [UserId]) -> StepFuture<'a, Removed> {
        self.saved.store(false, Ordering::SeqCst);
        Box::pin(async { Removed::All })
    }
    fn health<'a>(
        &'a self,
        address: &'a str,
    ) -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)> {
        SignInSteps::health(&self.flow, address)
    }
    fn server_icon<'a>(&'a self, target: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>> {
        SignInSteps::server_icon(&self.flow, target)
    }
    fn save_password<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        password: SecretString,
    ) -> StepFuture<'a, bool> {
        SignInSteps::save_password(&self.flow, key, user, password)
    }
    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        SignInSteps::drop_password(&self.flow, key, user)
    }
}

/// The app at launch, with one saved server that has Auto connect.
struct Rig {
    client: Client,
    profiles: Arc<ProfileStore>,
    steps: Arc<Slow>,
    sign_ins: SignIns,
    key: String,
}

fn rig(steps: Slow) -> Rig {
    let (tx, rx) = output_channel();
    let engine = Arc::new(FakeVoiceEngine::new(tx));
    let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
    let profiles = Arc::new(ProfileStore::new(None));
    let key = profiles.add("", "chat.example").unwrap();
    let user = UserId::new(7);
    profiles
        .remember(&key, "chat.example", "me", user, 5)
        .unwrap();
    profiles.set_login(&key, user, true).unwrap();
    let steps = Arc::new(steps);
    let sign_ins = SignIns::with_steps(
        client.handle(),
        Arc::clone(&steps) as _,
        Arc::clone(&profiles),
    );
    Rig {
        client,
        profiles,
        steps,
        sign_ins,
        key,
    }
}

fn slow(token: bool, keychain: Duration) -> Slow {
    Slow {
        flow: SignInFlow::in_memory(),
        token,
        keychain,
        password: Password::default(),
        passwords: AtomicU32::new(0),
        held: Mutex::default(),
        ended: Mutex::default(),
        server: None,
        started: Mutex::default(),
        saved: AtomicBool::new(false),
        gate: Mutex::default(),
    }
}

impl Rig {
    async fn launch(&self) -> Connected {
        let answer = self.sign_ins.launch(&self.key).await;
        let Some(Ok(Step::Connected(connected, _))) = answer else {
            panic!("the session starts");
        };
        *connected
    }

    async fn state(
        &self,
        session: SessionId,
        wanted: impl FnMut(&ConnectionState) -> bool,
    ) -> ConnectionState {
        let mut state = self.client.handle().connection_state(session).unwrap();
        state.wait_for(wanted).await.unwrap().clone()
    }

    fn passwords(&self) -> u32 {
        self.steps.passwords.load(Ordering::SeqCst)
    }
}

/// Launches a server with Auto connect; the session, how long it took and
/// how often a password was sent.
async fn launch(token: bool, keychain: Duration) -> (Connected, Duration, u32) {
    let rig = rig(slow(token, keychain));
    let started = Instant::now();
    let connected = rig.launch().await;
    (connected, started.elapsed(), rig.passwords())
}

/// A launch whose tab opened before the server said a word, and whose kept
/// sign-in the server then refused.
async fn refused(password: Password, held: Option<oneshot::Receiver<()>>) -> (Rig, SessionId) {
    let server = FakeServer::new();
    server.add_account("fresh", 7, "me");
    let rig = rig(Slow {
        password,
        held: Mutex::new(held),
        server: Some(server),
        ..slow(true, Duration::ZERO)
    });
    // The app takes note of each session that ended.
    let client = rig.client.handle();
    tokio::spawn(async move {
        loop {
            for group in client.deltas().take_all() {
                let ended = |d: &owncord_client::types::Delta| d.kind == DeltaKind::SessionEnded;
                if group.deltas.iter().any(ended) {
                    client.ack_session_ended(group.session_id);
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let connected = rig.launch().await;
    assert!(connected.waiting);
    let end = (rig.state(connected.session, |s| {
        matches!(s, ConnectionState::Terminal(_))
    }))
    .await;
    assert_eq!(end, ConnectionState::Terminal(TerminalReason::AuthFailed));
    assert_eq!(rig.passwords(), 0);
    assert_eq!(rig.profiles.list()[0].last_connected, Some(5));
    (rig, connected.session)
}

/// The tab opens with the kept session long before the server answers, and
/// the session is told that nobody asked.
#[tokio::test(start_paused = true)]
async fn a_launch_opens_the_tab_before_a_slow_server_answers() {
    let (connected, took, passwords) = launch(true, Duration::ZERO).await;
    assert!(connected.waiting);
    assert!(took < Duration::from_millis(500), "took {took:?}");
    assert_eq!(passwords, 0);
}

/// Edge case: without a kept session there is nothing to show, so a slow
/// keychain ends in the saved password and not in a try for later.
#[tokio::test(start_paused = true)]
async fn a_launch_without_a_kept_session_sends_the_saved_password() {
    let (connected, _, passwords) = launch(false, SLOW).await;
    assert!(!connected.waiting);
    assert_eq!(passwords, 1);
}

/// The saved password signs in, the new session takes the place of the
/// refused one, and its server accepts it.
#[tokio::test(start_paused = true)]
async fn a_kept_sign_in_refused_later_is_replaced_with_the_saved_password() {
    let (rig, old) = refused(Password::Right, None).await;
    let Some(Ok(Step::Connected(new, _))) = rig.sign_ins.renew(old).await else {
        panic!("a new session starts");
    };
    assert!(!new.waiting);
    assert_ne!(new.session, old);
    assert_eq!(rig.passwords(), 1);
    assert!(!rig.client.handle().has_session(old));
    let up = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
    rig.state(new.session, up).await;
    assert!(rig.steps.ended.lock().unwrap().is_empty());
}

/// Edge case: the password was changed elsewhere, or the server shows another
/// certificate. The session stays for the user to answer, and a refused
/// password is not sent again.
#[tokio::test(start_paused = true)]
async fn a_saved_password_that_fails_leaves_the_question_to_the_user() {
    let (rig, old) = refused(Password::Wrong, None).await;
    let answer = rig.sign_ins.renew(old).await;
    let Some(Err(failure)) = answer else {
        panic!("it fails");
    };
    assert_eq!(failure.kind, FailureKind::SavedPasswordGone);
    assert!(rig.client.handle().has_session(old));
    assert_eq!(rig.profiles.list()[0].remembered, None);
    assert!(rig.sign_ins.renew(old).await.is_none());
    assert_eq!(rig.passwords(), 1);

    let (rig, old) = refused(Password::OtherCertificate, None).await;
    let answer = rig.sign_ins.renew(old).await;
    assert!(matches!(answer, Some(Ok(Step::Certificate(_)))));
    assert!(rig.client.handle().has_session(old));
    assert!(rig.profiles.list()[0].remembered.is_some());
}

/// Edge case: the user closes the tab, or removes the server, while the
/// password is on its way. Nothing comes back, and the sign-in the server
/// made is ended.
#[tokio::test(start_paused = true)]
async fn a_tab_the_user_closed_is_not_replaced() {
    for remove in [false, true] {
        let (release, held) = oneshot::channel();
        let (rig, old) = refused(Password::Right, Some(held)).await;
        let renewed = tokio::spawn(rig.sign_ins.renew(old));
        while rig.passwords() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        if remove {
            let server = rig.profiles.forget(&rig.key).unwrap();
            rig.sign_ins.forget_server(server).await;
        } else {
            rig.sign_ins.close(old).unwrap().await;
        }
        drop(release);
        let answer = renewed.await.unwrap();
        assert!(!matches!(answer, Some(Ok(_))), "remove: {remove}");
        assert!(!rig.client.handle().has_session(old));
        assert_eq!(*rig.steps.ended.lock().unwrap(), ["fresh"]);
        assert_eq!(rig.profiles.list().len(), usize::from(!remove));
    }
}

/// How the user ends a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    LogOut,
    Close,
    Remove,
}

impl Rig {
    /// Ends the sign-in of `session`, which the tab of the user names. The
    /// call decides; what it returns does the rest.
    fn end(&self, session: SessionId, by: By) -> tokio::task::JoinHandle<()> {
        match by {
            By::LogOut => {
                let (_, end) = self.sign_ins.log_out(session).unwrap();
                tokio::spawn(async move { assert_eq!(end.await, []) })
            }
            By::Close => tokio::spawn(self.sign_ins.close(session).unwrap()),
            By::Remove => {
                let key = self.sign_ins.server_of(session).unwrap();
                let server = self.profiles.forget(&key).unwrap();
                let end = self.sign_ins.forget_server(server);
                tokio::spawn(async move { drop(end.await) })
            }
        }
    }

    /// No session runs or is noted, and only a closed tab leaves something
    /// saved.
    fn assert_ended(&self, by: By, hint: &str) {
        let client = self.client.handle();
        for session in self.steps.started.lock().unwrap().iter() {
            assert!(!client.has_session(*session), "{hint}");
            assert_eq!(self.sign_ins.server_of(*session), None, "{hint}");
        }
        let kept = by == By::Close;
        assert_eq!(self.steps.saved.load(Ordering::SeqCst), kept, "{hint}");
        let list = self.profiles.list();
        let remembered = kept.then(|| UserId::new(7).unwrap());
        assert_eq!(list.first().and_then(|s| s.remembered), remembered);
        assert!(self.profiles.leftovers().is_empty(), "{hint}");
        assert_eq!(list.len(), usize::from(by != By::Remove), "{hint}");
    }
}

/// While the new session starts, the user can still log out of the server,
/// close its tab or remove it: neither session is left, and after a log out
/// or a removal nothing of either is saved.
#[tokio::test(start_paused = true)]
async fn the_user_can_end_a_sign_in_that_is_being_replaced() {
    for gate in [Gate::Ready, Gate::Started] {
        for by in [By::LogOut, By::Close, By::Remove] {
            let hint = format!("{gate:?}, {by:?}");
            let (rig, old) = refused(Password::Right, None).await;
            let release = rig.steps.hold(gate);
            let renewed = tokio::spawn(rig.sign_ins.renew(old));
            while rig.steps.gate.lock().unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(!rig.client.handle().has_session(old), "{hint}");
            let end = rig.end(old, by);
            assert!(rig.sign_ins.close(old).is_none(), "{hint}: only once");
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(release);
            assert!(renewed.await.unwrap().is_none(), "{hint}");
            end.await.unwrap();
            rig.assert_ended(by, &hint);
            // One that did not start is ended on the server.
            let ended = usize::from(gate == Gate::Ready);
            assert_eq!(rig.steps.ended.lock().unwrap().len(), ended, "{hint}");
        }
    }
}

/// Edge case: the new session is there, and the tab still names the old one.
#[tokio::test(start_paused = true)]
async fn the_user_can_end_a_sign_in_that_was_just_replaced() {
    for by in [By::LogOut, By::Close, By::Remove] {
        let (rig, old) = refused(Password::Right, None).await;
        let answer = rig.sign_ins.renew(old).await;
        assert!(matches!(answer, Some(Ok(Step::Connected(..)))));
        rig.end(old, by).await.unwrap();
        rig.assert_ended(by, &format!("{by:?}"));
    }
}

/// Edge case: the new session does not start. The one it was to replace is
/// gone, so nothing counts as signed in.
#[tokio::test(start_paused = true)]
async fn a_replacement_that_does_not_start_leaves_no_sign_in() {
    let (rig, old) = refused(Password::Right, None).await;
    rig.steps.hold(Gate::Ready).send(()).unwrap();
    let answer = rig.sign_ins.renew(old).await;
    assert!(matches!(answer, Some(Ok(Step::SigningOut))));
    assert_eq!(rig.sign_ins.server_of(old), None);
}

/// The saved list says when the server let the kept sign-in in, not when the
/// tab opened. Edge case: a server removed in between stays away.
#[tokio::test(start_paused = true)]
async fn a_server_that_answers_later_was_connected_then() {
    for remove in [false, true] {
        let server = FakeServer::new();
        server.add_account("kept", 7, "me");
        let rig = rig(Slow {
            server: Some(server),
            ..slow(true, Duration::ZERO)
        });
        let connected = rig.launch().await;
        assert!(connected.waiting);
        assert_eq!(rig.profiles.list()[0].last_connected, Some(5));
        if remove {
            rig.profiles.forget(&rig.key).unwrap();
        }
        let up = |s: &ConnectionState| matches!(s, ConnectionState::Connected { .. });
        rig.state(connected.session, up).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        let last: Vec<_> = (rig.profiles.list().iter())
            .map(|s| s.last_connected > Some(5))
            .collect();
        assert_eq!(last, vec![true; usize::from(!remove)]);
    }
}
