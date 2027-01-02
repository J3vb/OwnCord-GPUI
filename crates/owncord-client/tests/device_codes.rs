//! Signing in with a QR code over a local HTTP server, both ways: what each
//! step sends, what it shows, and how it ends.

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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_client::device_codes::add_phone::{
    AddPhone, AddPhoneApi, AddPhoneError, PhoneNews, PhoneRequestId, ScanError,
};
use owncord_client::device_codes::scan::ScannedCode;
use owncord_client::device_codes::sign_in::PhoneStep;
use owncord_client::flow::{SavedPassword, SignIns, Step, StepResult};
use owncord_client::types::FailureKind;
use owncord_client::{Client, ClientTimings, ProfileStore, SignInFlow};
use owncord_platform::{Keychain, KeyringBackend};
use owncord_proto::UserId;
use owncord_transport::{
    AddrPolicy, PinSnapshot, PinStore, RestCalls, ServerAddr, Transport, TransportOptions,
};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

const POLICY: AddrPolicy = AddrPolicy {
    allow_plain_loopback: true,
};

type Seen = Arc<Mutex<Vec<String>>>;

/// Answers each request with the next reply (status 0: hangs up instead) and
/// keeps what it got: "METHOD path bearer body".
async fn serve(replies: Vec<(u16, &'static str)>) -> (String, Seen) {
    serve_held(replies, Arc::new(Semaphore::new(Semaphore::MAX_PERMITS))).await
}

/// [`serve`], with each reply held back until `gate` lets one through.
async fn serve_held(replies: Vec<(u16, &'static str)>, gate: Arc<Semaphore>) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        for (status, body) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_request(&mut socket).await;
            log.lock().unwrap().push(request);
            gate.acquire().await.unwrap().forget();
            if status == 0 {
                continue;
            }
            let reply = format!(
                "HTTP/1.1 {status} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
            socket.shutdown().await.ok();
        }
    });
    (address, seen)
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> String {
    let (mut got, mut buf) = (Vec::new(), [0u8; 2048]);
    loop {
        let n = socket.read(&mut buf).await.unwrap();
        assert!(n > 0, "the client closed early");
        got.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&got).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let header = |name: &str| {
            head.lines().find_map(|l| {
                let (key, value) = l.split_once(": ")?;
                key.eq_ignore_ascii_case(name).then(|| value.to_owned())
            })
        };
        let length = header("content-length").map_or(0, |v| v.parse().unwrap());
        if body.len() >= length {
            let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1");
            let bearer = header("authorization").unwrap_or_else(|| "-".into());
            return format!("{line} {bearer} {body}");
        }
    }
}

fn seen(log: &Seen) -> Vec<String> {
    log.lock().unwrap().clone()
}

struct SignInRig {
    sign_ins: SignIns,
    flow: Arc<SignInFlow>,
    profiles: Arc<ProfileStore>,
    address: String,
    seen: Seen,
    _client: Client,
}

impl SignInRig {
    async fn new(replies: Vec<(u16, &'static str)>) -> Self {
        Self::over(serve(replies).await)
    }

    fn over(served: (String, Seen)) -> Self {
        Self::with_pins(served, PinStore::new(None))
    }

    fn with_pins((address, seen): (String, Seen), pins: PinStore) -> Self {
        let (outputs, events) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(outputs));
        let client = Client::start(engine, events, ClientTimings::default(), || {}).unwrap();
        let profiles = Arc::new(ProfileStore::new(None));
        let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        let flow = SignInFlow::new(Arc::new(pins), Some(keychain), POLICY);
        let flow = Arc::new(flow);
        let sign_ins = SignIns::with_steps(client.handle(), flow.clone(), Arc::clone(&profiles));
        Self {
            sign_ins,
            flow,
            profiles,
            address,
            seen,
            _client: client,
        }
    }

    /// Saves the server with the password of `user`, who signs in at launch;
    /// the server's key.
    async fn remember(&self, user: UserId, name: &str) -> String {
        let key = ServerAddr::parse(&self.address, POLICY).unwrap();
        let key = key.key().as_str().to_owned();
        let saved = self.flow.save_password(&key, user, password()).await;
        assert!(saved);
        (self.profiles)
            .remember(&key, &self.address, name, Some(user), 1)
            .unwrap();
        self.profiles.set_login(&key, Some(user), true).unwrap();
        key
    }

    async fn code(&self) -> StepResult {
        self.sign_ins.phone_code(self.address.clone()).await
    }

    /// Takes a code a signed-in PC showed, which may name its certificate.
    async fn scan(&self, cert: Option<&str>) -> StepResult {
        let code = ScannedCode::for_test(&self.address, "c0de", cert);
        self.sign_ins.scanned_code(code).await
    }

    /// The phone signs in, and nothing is asked after that.
    async fn signs_in(&self) {
        let Ok(Step::Connected(done, _)) = self.sign_ins.wait_for_phone().await else {
            panic!("not signed in");
        };
        assert_eq!(done.user.map(UserId::get), Some(7));
        assert!(self.is_over().await);
    }

    /// Whether there is nothing left to wait for.
    async fn is_over(&self) -> bool {
        let asked = seen(&self.seen).len();
        let step = self.sign_ins.wait_for_phone().await;
        step.is_err_and(|e| e.kind == FailureKind::Session) && seen(&self.seen).len() == asked
    }
}

const OPENED: (u16, &str) = (201, r#"{"code":"c0de","secret":"s3cret","expires_in":120}"#);
const CONFIRM: (u16, &str) = (
    200,
    r#"{"status":"confirm","number":"07","username":"alex"}"#,
);
const APPROVED: (u16, &str) = (
    200,
    r#"{"status":"approved","token":"t0ken","user":{"id":7,"username":"alex"}}"#,
);

/// The code, the number, then a session, and the server is in the list.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_signs_this_pc_in() {
    let rig = SignInRig::new(vec![OPENED, CONFIRM, APPROVED]).await;
    let Ok(Step::Phone(PhoneStep::Code { text, lasts, .. })) = rig.code().await else {
        panic!("no code");
    };
    assert!(
        text.as_str()
            .starts_with("owncord-signin:ok?v=1&h=127.0.0.1")
    );
    assert!(text.as_str().ends_with("&c=c0de"));
    assert_eq!(lasts, Duration::from_secs(120));

    let step = rig.sign_ins.wait_for_phone().await;
    let Ok(Step::Phone(PhoneStep::Number(shown))) = step else {
        panic!("no number");
    };
    assert_eq!((&*shown.number, &*shown.username), ("07", "alex"));

    rig.signs_in().await;
    let saved = rig.profiles.list();
    assert_eq!(saved.len(), 1);
    assert_eq!((&*saved[0].username, saved[0].remembered), ("alex", None));
    let polls = r#"POST /api/v1/auth/device-code/poll - {"secret":"s3cret"}"#;
    assert_eq!(
        seen(&rig.seen)[..3],
        ["POST /api/v1/auth/device-code - {}", polls, polls]
    );
}

/// What was remembered for the account that signs in stays, and so does Auto
/// connect; another account's goes.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_sign_in_keeps_only_its_own_saved_password() {
    for (saved, stays) in [(7, true), (8, false)] {
        let rig = SignInRig::new(vec![OPENED, APPROVED]).await;
        let user = UserId::new(saved).unwrap();
        let key = rig.remember(user, "alex").await;
        assert!(rig.code().await.is_ok());
        let step = rig.sign_ins.wait_for_phone().await;
        assert!(matches!(step, Ok(Step::Connected(..))));
        let server = rig.profiles.list().remove(0);
        assert_eq!(server.remembered, stays.then_some(user), "user {saved}");
        assert_eq!(server.auto_login, stays, "user {saved}");
        // The other account's goes once the session runs.
        if let Some(removals) = rig.sign_ins.retry_removals() {
            removals.await;
        }
        let found = rig.flow.saved_password(&key, user).await;
        assert_eq!(
            matches!(found, SavedPassword::Found(_)),
            stays,
            "user {saved}"
        );
    }
}

/// Edge: the user goes back to the password while the answer with the
/// session is on its way. No session starts, and the one the server made is
/// ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_comes_after_a_cancel_is_ended() {
    let gate = Arc::new(Semaphore::new(1));
    let served = serve_held(vec![OPENED, APPROVED, (204, "")], Arc::clone(&gate)).await;
    let rig = SignInRig::over(served);
    assert!(rig.code().await.is_ok());
    let waiting = tokio::spawn(rig.sign_ins.wait_for_phone());
    // The cancel comes while the server answers the question.
    while rig.seen.lock().unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let cancelled = rig.sign_ins.cancel().expect("nothing answered yet");
    gate.add_permits(2);
    let step = waiting.await.unwrap();
    cancelled.await;
    assert_eq!(step.err().unwrap().kind, FailureKind::Session);
    assert!(rig.profiles.list().is_empty());
    let all = seen(&rig.seen);
    assert!(
        all[2].starts_with("POST /api/v1/auth/logout Bearer t0ken"),
        "{all:?}"
    );
}

/// A cancel before the next question asks nothing any more.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_wait_asks_no_more() {
    let rig = SignInRig::new(vec![OPENED, APPROVED]).await;
    assert!(rig.code().await.is_ok());
    let waiting = tokio::spawn(rig.sign_ins.wait_for_phone());
    tokio::time::sleep(Duration::from_millis(50)).await;
    rig.sign_ins.cancel().unwrap().await;
    assert!(waiting.await.unwrap().is_err());
    assert_eq!(seen(&rig.seen).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_that_is_not_to_be_had_says_why() {
    let not_found = r#"{"error":"NOT_FOUND","message":"not found"}"#;
    let rig = SignInRig::new(vec![(404, not_found), (404, ""), (0, "")]).await;
    for want in [FailureKind::NoPhoneSignIn, FailureKind::NoPhoneSignIn] {
        assert_eq!(rig.code().await.err().unwrap().kind, want);
    }
    assert!(matches!(
        rig.code().await.err().unwrap().kind,
        FailureKind::Unreachable(_)
    ));
    assert!(rig.is_over().await);
}

/// A turned down sign-in and one that ran out end the attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_is_over_leaves_nothing_pending() {
    let refused = (200, r#"{"status":"refused"}"#);
    let banned = (403, r#"{"error":"FORBIDDEN","message":"no entry"}"#);
    let ends = [refused, banned, (404, "")].map(|end| async move {
        let rig = SignInRig::new(vec![OPENED, end]).await;
        assert!(rig.code().await.is_ok());
        let step = rig.sign_ins.wait_for_phone().await;
        assert!(rig.is_over().await);
        step
    });
    let [refused, banned, gone] = ends;
    let (refused, banned, gone) = tokio::join!(refused, banned, gone);
    assert_eq!(refused.err().unwrap().kind, FailureKind::NotApproved);
    let banned = banned.err().unwrap();
    assert_eq!(banned.kind, FailureKind::Refused);
    assert_eq!(banned.said.unwrap().message.as_deref(), Some("no entry"));
    assert!(matches!(gone, Ok(Step::Phone(PhoneStep::Over))));
}

const CLAIMED: (u16, &str) = (
    200,
    r#"{"secret":"s3cret","number":"07","username":"alex"}"#,
);
const INFO: (u16, &str) = (200, r#"{"name":"x","qr_sign_in":true}"#);

/// The code of a signed-in PC: whose account it is, then a session.
#[tokio::test(flavor = "multi_thread")]
async fn a_scanned_code_signs_this_device_in() {
    let rig = SignInRig::new(vec![CLAIMED, CONFIRM, APPROVED]).await;
    let Ok(Step::Phone(PhoneStep::Confirm { number, host })) = rig.scan(None).await else {
        panic!("no question");
    };
    assert_eq!((&*number.number, &*number.username), ("07", "alex"));
    assert!(host.starts_with("127.0.0.1:"), "{host}");
    // Nothing is asked before the user said that it is their account.
    assert_eq!(seen(&rig.seen).len(), 1);

    rig.signs_in().await;
    assert_eq!(rig.profiles.list().len(), 1);
    let polls = r#"POST /api/v1/auth/device-code/poll - {"secret":"s3cret"}"#;
    assert_eq!(
        seen(&rig.seen)[..3],
        [
            r#"POST /api/v1/auth/device-code/claim - {"code":"c0de"}"#,
            polls,
            polls
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scanned_code_that_leads_nowhere_says_why() {
    let rig = SignInRig::new(vec![
        (404, r#"{"error":"NOT_FOUND","message":"not found"}"#),
        (403, r#"{"error":"FORBIDDEN","message":"no entry"}"#),
        (200, r#"{"secret":"s3cret","number":"7","username":"alex"}"#),
        (0, ""),
    ])
    .await;
    let used = rig.scan(None).await;
    assert!(matches!(used, Ok(Step::Phone(PhoneStep::Over))));
    let refused = rig.scan(None).await.err().unwrap();
    assert_eq!(refused.said.unwrap().message.as_deref(), Some("no entry"));
    // A number nobody could type on the PC is no answer.
    assert!(rig.scan(None).await.is_err());
    let away = rig.scan(None).await.err().unwrap();
    assert!(matches!(away.kind, FailureKind::Unreachable(_)));
    assert!(rig.is_over().await);
}

/// The code goes only to the server whose certificate it names.
#[tokio::test(flavor = "multi_thread")]
async fn a_scanned_code_goes_to_no_other_certificate() {
    let (this, other) = ("0a".repeat(32), "0b".repeat(32));
    for (named, goes) in [(this.as_str(), true), (other.as_str(), false)] {
        let served = serve(vec![INFO, CLAIMED]).await;
        let addr = ServerAddr::parse(&served.0, POLICY).unwrap();
        let trusted = PinSnapshot {
            certs: [(addr.key().as_str().to_owned(), vec!["0a"; 32].join(":"))].into(),
            ..PinSnapshot::default()
        };
        let pins = PinStore::from_snapshot(trusted, None).unwrap();
        let rig = SignInRig::with_pins(served, pins);
        let step = rig.scan(Some(named)).await;
        let asked = seen(&rig.seen);
        assert!(asked[0].starts_with("GET /api/v1/server-info"), "{asked:?}");
        if goes {
            assert!(matches!(step, Ok(Step::Phone(PhoneStep::Confirm { .. }))));
            assert_eq!(asked.len(), 2);
        } else {
            assert_eq!(step.err().unwrap().kind, FailureKind::OtherCertificate);
            assert_eq!(asked.len(), 1);
            assert!(rig.is_over().await);
        }
    }
}

/// Edge: the user cancels while the server shows its certificate. The code
/// stays unused, and a certificate that is not the one of the code is no
/// news for the next one.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_scan_does_not_use_the_code() {
    let gate = Arc::new(Semaphore::new(0));
    let served = serve_held(vec![INFO, CLAIMED], Arc::clone(&gate)).await;
    let rig = Arc::new(SignInRig::over(served));
    let scanning = tokio::spawn({
        let rig = Arc::clone(&rig);
        async move { rig.scan(Some(&"0a".repeat(32))).await }
    });
    while rig.seen.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let cancelled = rig.sign_ins.cancel().expect("nothing answered yet");
    gate.add_permits(2);
    let step = scanning.await.unwrap();
    cancelled.await;
    assert_eq!(step.err().unwrap().kind, FailureKind::Session);
    assert_eq!(seen(&rig.seen).len(), 1, "no claim");
}

async fn add_phone(replies: Vec<(u16, &'static str)>) -> (AddPhone, Seen) {
    let (address, seen) = serve(replies).await;
    let addr = ServerAddr::parse(&address, POLICY).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    (
        AddPhone::new(RestCalls::new(Arc::new(transport), "t0ken".into())),
        seen,
    )
}

const ADDED: (u16, &str) = (201, r#"{"id":"r3q","code":"c0de","expires_in":120}"#);

fn password() -> SecretString {
    "hunter22".into()
}

#[tokio::test]
async fn a_phone_is_added_with_the_password_and_its_number() {
    let scanned = r#"{"id":"r3q","status":"confirm","device":"OwnCord-Client/3","ip":"192.0.2.9","same_address":true,"expires_in":170}"#;
    let (api, log) = add_phone(vec![
        INFO,
        ADDED,
        (0, ""),
        (200, scanned),
        (204, ""),
        (200, r#"{"id":"r3q","status":"done"}"#),
    ])
    .await;
    assert_eq!(api.supported().await, Ok(true));
    let code = api.open(password()).await.unwrap();
    assert!(code.text.as_str().starts_with("owncord-signin:add?v=1&h="));
    // The connection drops once in between.
    let news = api.news(code.id.clone(), None).await.unwrap();
    let PhoneNews::Scanned(phone) = &news else {
        panic!("{news:?}");
    };
    assert_eq!(phone.ip, "192.0.2.9");
    api.approve(code.id.clone(), "07".into()).await.unwrap();
    let news = api.news(code.id, Some(news)).await;
    assert_eq!(news, Ok(PhoneNews::SignedIn));
    let asked = "GET /api/v1/users/me/device-codes/r3q Bearer t0ken ";
    assert_eq!(
        seen(&log),
        [
            "GET /api/v1/server-info - ",
            r#"POST /api/v1/users/me/device-codes Bearer t0ken {"password":"hunter22"}"#,
            asked,
            asked,
            r#"POST /api/v1/users/me/device-codes/r3q/approve Bearer t0ken {"number":"07"}"#,
            asked,
        ]
    );
}

/// The app on a phone scans the code of a new PC, which shows the number.
#[tokio::test]
async fn a_pc_is_let_in_with_its_code() {
    let asks = r#"{"id":"r3q","status":"confirm","device":"OwnCord-Client/3","ip":"192.0.2.9","same_address":true,"expires_in":170}"#;
    let old = r#"{"id":"r3q","status":"confirm","device":"x","ip":"192.0.2.9","expires_in":170}"#;
    let (api, log) = add_phone(vec![(200, asks), (200, old)]).await;
    let code = ScannedCode::for_test("chat.example.com", "c0de", None);
    let (id, pc) = api.scan(code.clone()).await.unwrap();
    assert_eq!(Some(id), PhoneRequestId::new("r3q"));
    assert_eq!((&*pc.device, &*pc.ip), ("OwnCord-Client/3", "192.0.2.9"));
    assert!(pc.same_address);
    // A server that does not say where it is counts as another network.
    assert!(!api.scan(code).await.unwrap().1.same_address);
    assert_eq!(
        seen(&log)[0],
        r#"POST /api/v1/users/me/device-codes/scan Bearer t0ken {"code":"c0de"}"#
    );
}

#[tokio::test]
async fn a_code_of_a_pc_that_leads_nowhere_says_why() {
    let bad_id = r#"{"id":"../../logout","status":"confirm","device":"x","ip":"192.0.2.9"}"#;
    let (api, _) = add_phone(vec![
        (404, ""),
        (404, ""),
        (403, ""),
        (500, ""),
        (200, bad_id),
        (0, ""),
    ])
    .await;
    let here = api.only_here().unwrap();
    let other = ScanError::OtherServer {
        theirs: "other.example".into(),
        mine: here.clone(),
    };
    for (host, want) in [
        (&*here, ScanError::Over),
        ("other.example", other),
        (&*here, ScanError::Refused),
        (&*here, ScanError::Failed),
        (&*here, ScanError::Failed),
        (&*here, ScanError::Failed),
    ] {
        let code = ScannedCode::for_test(host, "c0de", None);
        assert_eq!(api.scan(code).await.err(), Some(want));
    }
}

/// The code names the certificate this PC trusts for the server.
#[tokio::test]
async fn the_code_for_a_phone_names_the_trusted_certificate() {
    let (address, _) = serve(vec![ADDED]).await;
    let addr = ServerAddr::parse(&address, POLICY).unwrap();
    let pin = vec!["0a"; 32].join(":");
    let trusted = PinSnapshot {
        certs: [(addr.key().as_str().to_owned(), pin)].into(),
        ..PinSnapshot::default()
    };
    let pins = Arc::new(PinStore::from_snapshot(trusted, None).unwrap());
    let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    let api = AddPhone::new(RestCalls::new(Arc::new(transport), "t0ken".into()));
    let code = api.open(password()).await.unwrap();
    let named = format!("&c=c0de&fp={}", "0a".repeat(32));
    assert!(code.text.as_str().ends_with(&named));
}

#[tokio::test]
async fn a_refusal_says_what_to_do_next() {
    let (api, _) = add_phone(vec![
        (400, r#"{"error":"INVALID_INPUT","message":"x"}"#),
        (404, ""),
        (429, ""),
        (500, ""),
        (
            201,
            r#"{"id":"../../logout","code":"c0de","expires_in":120}"#,
        ),
        (400, ""),
        (404, ""),
        (429, ""),
        (0, ""),
    ])
    .await;
    for want in [
        AddPhoneError::WrongPassword,
        AddPhoneError::Unsupported,
        AddPhoneError::RateLimited,
        AddPhoneError::Failed,
        AddPhoneError::Failed,
    ] {
        assert_eq!(api.open(password()).await, Err(want));
    }
    let id = PhoneRequestId::new("r3q").unwrap();
    for want in [
        AddPhoneError::Refused,
        AddPhoneError::Over,
        AddPhoneError::RateLimited,
        AddPhoneError::Failed,
    ] {
        assert_eq!(api.approve(id.clone(), "07".into()).await, Err(want));
    }
}

#[tokio::test]
async fn a_server_on_this_pc_is_no_use_to_a_phone() {
    let (api, _) = add_phone(Vec::new()).await;
    assert!(api.only_here().unwrap().starts_with("127.0.0.1:"));
    let addr = ServerAddr::parse("chat.example.com", AddrPolicy::default()).unwrap();
    let pins = Arc::new(PinStore::new(None));
    let transport = Transport::new(addr, pins, TransportOptions::default()).unwrap();
    let api = AddPhone::new(RestCalls::new(Arc::new(transport), "t0ken".into()));
    assert_eq!(api.only_here(), None);
}
