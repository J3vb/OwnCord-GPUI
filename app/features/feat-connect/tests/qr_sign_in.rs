//! Signing in by a phone (UI-170): the code, the number and every way back
//! to the form. And by a code this device scans.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use feat_connect::qr_sign_in::MAX_CODES;
use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, ConnectView, PhoneNumber, PhoneStep, RecoverForm,
    RegisterForm, Registrations, SavedFileNotice, ScannedCode, SignInRequest, SignedInfo,
    StepFailure, StepTask,
};
use gpui::{
    App, AppContext as _, Entity, Modifiers, SharedString, Task, TestAppContext, VisualTestContext,
    px, size,
};
use owncord_client::device_codes::QrText;
use owncord_client::types::{FailureKind, SecretString, SessionId, UserId, VideoViews};
use owncord_client::{ProfileError, SavedServer, ServerHealth};
use owncord_ui::testing::ScannedCamera;
use owncord_ui::{DestinationRegistry, Key, Text, streamer};
use owncord_viewmodel::{TimeZone, ViewModels};

type Reply = Result<BackendStep, StepFailure>;

/// Answers each step a second after it was asked. The last one too: a step
/// that waits keeps the app's models, also after the test.
#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
    replies: RefCell<VecDeque<Reply>>,
    /// The session starts already: too late to cancel.
    connecting: Cell<bool>,
    /// The camera, on a device that scans codes.
    sees: RefCell<Option<VideoViews>>,
}

impl Fake {
    fn step(&self, call: &str, cx: &App) -> StepTask {
        self.calls.borrow_mut().push(call.to_owned());
        let reply = self.replies.borrow_mut().pop_front();
        let reply = reply.expect("the test has an answer to each step");
        let timer = cx.background_executor().timer(Duration::from_secs(1));
        cx.background_executor().spawn(async move {
            timer.await;
            reply
        })
    }
}

struct Shared(Rc<Fake>);

impl ConnectBackend for Shared {
    fn phone_code(&self, address: &str, cx: &mut App) -> StepTask {
        self.0.step(&format!("code {address}"), cx)
    }
    fn scanner(&self) -> Option<VideoViews> {
        self.0.sees.borrow().clone()
    }
    fn scanned_code(&self, code: ScannedCode, cx: &mut App) -> StepTask {
        self.0.step(&format!("scanned {}", code.host), cx)
    }
    fn wait_for_phone(&self, cx: &mut App) -> StepTask {
        self.0.step("wait", cx)
    }
    fn trust_certificate(&self, _: SharedString, cx: &mut App) -> StepTask {
        self.0.step("trust", cx)
    }
    fn abandon(&self, _: &mut App) {
        self.0.calls.borrow_mut().push("abandon".into());
    }
    fn close_ended(&self, session: SessionId, _: &mut App) {
        let id = session.get();
        self.0.calls.borrow_mut().push(format!("close {id}"));
    }
    fn cancel(&self, _: &mut App) -> bool {
        self.0.calls.borrow_mut().push("cancel".into());
        !self.0.connecting.get()
    }
    fn saved_servers(&self) -> Vec<SavedServer> {
        Vec::new()
    }
    fn saved_file_notices(&self) -> Vec<SavedFileNotice> {
        Vec::new()
    }
    fn check_health(&self, _: &str, _: &mut App) -> Task<ServerHealth> {
        Task::ready(ServerHealth::Untrusted)
    }
    fn registrations(&self, _: &str, _: &mut App) -> Task<Option<Registrations>> {
        Task::ready(None)
    }
    fn sign_in(&self, _: SignInRequest, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn come_back(&self, _: &str, _: Option<UserId>, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn verify_totp(&self, _: SecretString, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn look_up(&self, _: &str, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn register(&self, _: RegisterForm, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn recover(&self, _: RecoverForm, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn retry_connect(&self, _: &mut App) -> StepTask {
        unreachable!()
    }
    fn forget_server(&self, _: &str, _: &mut App) {}
    fn add_server(&self, _: &str, _: &str) -> Result<String, ProfileError> {
        unreachable!()
    }
    fn edit_server(&self, _: &str, _: &str, _: &str, _: &mut App) -> Result<String, ProfileError> {
        unreachable!()
    }
    fn set_auto_login(&self, _: &str, _: bool, _: &mut App) -> Task<bool> {
        Task::ready(false)
    }
}

struct Screen {
    fake: Rc<Fake>,
    view: Entity<ConnectView>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

impl Screen {
    fn open(cx: &mut TestAppContext, replies: impl IntoIterator<Item = Reply>) -> Self {
        owncord_ui::testing::init(cx);
        let fake = Rc::new(Fake::default());
        fake.replies.borrow_mut().extend(replies);
        let models =
            cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
        let backend: Rc<dyn ConnectBackend> = Rc::new(Shared(Rc::clone(&fake)));
        cx.update(|cx| {
            let registry = &mut DestinationRegistry::default();
            feat_connect::register(registry, models.clone(), Rc::clone(&backend), cx);
        });
        let m = models.clone();
        let (view, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(1280.), px(900.)), move |w, cx| {
                cx.new(|cx| ConnectView::new(backend, m, w, cx))
            });
        Self {
            fake,
            view,
            models,
            vcx,
        }
    }

    /// Types the server's address and presses the button.
    fn start(cx: &mut TestAppContext, replies: impl IntoIterator<Item = Reply>) -> Self {
        let mut s = Self::open(cx, replies);
        s.vcx.simulate_input("chat.example:8443");
        s.press();
        s
    }

    fn press(&mut self) {
        let at = self.vcx.debug_bounds("qr-sign-in-button").unwrap();
        self.vcx.simulate_click(at.center(), Modifiers::default());
        self.vcx.run_until_parked();
    }

    fn wait(&mut self, secs: u64) {
        for _ in 0..secs {
            self.vcx.executor().advance_clock(Duration::from_secs(1));
            self.vcx.run_until_parked();
        }
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn number(&mut self) -> Option<String> {
        self.vcx.read_entity(&self.view, |v, cx| {
            let panel = v.qr_sign_in()?;
            panel.read(cx).number().map(str::to_owned)
        })
    }

    fn error(&mut self) -> Vec<SharedString> {
        self.vcx
            .read_entity(&self.view, |v, _| v.flow().error_lines())
    }

    fn on_form(&mut self) -> bool {
        self.drawn("qr-sign-in-button") && !self.drawn("qr-sign-in")
    }

    fn calls(&self) -> Vec<String> {
        self.fake.calls.borrow().clone()
    }
}

fn code() -> Reply {
    Ok(BackendStep::Phone(PhoneStep::Code {
        text: QrText::for_test("owncord-signin:ok?v=1&h=chat.example%3A8443&c=x"),
        host: "chat.example:8443".into(),
        lasts: Duration::from_secs(120),
    }))
}

fn number() -> Reply {
    Ok(BackendStep::Phone(PhoneStep::Number(PhoneNumber {
        number: "47".into(),
        username: "alice".into(),
    })))
}

fn over() -> Reply {
    Ok(BackendStep::Phone(PhoneStep::Over))
}

/// The ways a request ends after the number, each with what is said.
fn ends() -> [(Reply, Key); 3] {
    let no_session = BackendStep::NotConnected(FailureKind::Session);
    [
        (over(), Key::ErrorQrNumberExpired),
        (Err(FailureKind::NotApproved.into()), Key::ErrorNotApproved),
        (Ok(no_session), Key::ErrorSessionFailed),
    ]
}

fn connected(session: SessionId) -> Reply {
    Ok(BackendStep::Connected(SignedInfo {
        waiting: false,
        notes: Vec::new(),
        session,
        server: "chat.example:8443".into(),
        user_name: Some("alice".into()),
        user: None,
        last_channel: None,
        drafts: Vec::new(),
    }))
}

fn line(key: Key) -> Vec<SharedString> {
    vec![Text::new(key).resolve()]
}

#[gpui::test]
fn a_phone_signs_this_pc_in(cx: &mut TestAppContext) {
    let session = SessionId::new(7).unwrap();
    let mut s = Screen::start(cx, [code(), number(), connected(session)]);
    // The panel shows while the code is on its way, and keeps its size.
    let card = s.vcx.debug_bounds("qr-card").unwrap();
    s.wait(1);
    assert_eq!(s.vcx.debug_bounds("qr-card"), Some(card));
    s.wait(1);
    assert!(s.drawn("qr-sign-in-number") && !s.drawn("qr-card"));
    assert_eq!(s.number().as_deref(), Some("47"));
    s.wait(1);
    assert_eq!(s.calls(), ["code chat.example:8443", "wait", "wait"]);
    let models = s.models.clone();
    s.vcx.read_entity(&models, |m, cx| {
        assert!(m.servers.read(cx).entry(session).is_some());
    });
    assert!(!s.drawn("qr-sign-in"));
    let ready = owncord_viewmodel::fixtures::ready(session, 1);
    (s.vcx).update(|_, cx| models.update(cx, |m, cx| m.apply_group(ready, cx)));
    s.vcx.run_until_parked();
    assert!(s.drawn("connected"));
    s.wait(1);
    assert!(s.on_form());
}

/// The code names the server: nobody who watches a stream can scan it.
#[gpui::test]
fn the_code_is_covered_in_streamer_mode(cx: &mut TestAppContext) {
    let mut s = Screen::start(cx, [code(), Err(FailureKind::NotApproved.into())]);
    s.wait(1);
    let card = s.vcx.debug_bounds("qr-card").unwrap();
    s.vcx.update(|_, cx| streamer::set(true, cx));
    s.vcx.run_until_parked();
    assert!(!s.drawn("qr-card"));
    let covered = s.vcx.debug_bounds("qr-covered");
    assert_eq!(covered, Some(card), "nothing moves");
    s.vcx.update(|_, cx| streamer::set(false, cx));
    s.vcx.run_until_parked();
    assert!(s.drawn("qr-card") && !s.drawn("qr-covered"));
    s.wait(1);
    assert!(s.on_form());
}

/// A code nobody scans gives way to the next, a few times.
#[gpui::test]
fn an_old_code_gives_way_to_a_new_one(cx: &mut TestAppContext) {
    let rounds = (0..MAX_CODES).flat_map(|_| [code(), over()]);
    let mut s = Screen::start(cx, rounds);
    let last = u64::from(MAX_CODES) * 2;
    s.wait(last - 1);
    assert!(s.drawn("qr-card"));
    s.wait(1);
    assert!(s.on_form());
    assert_eq!(s.error(), line(Key::ErrorQrExpired));
    let codes = s.calls().iter().filter(|c| c.starts_with("code")).count();
    assert_eq!(codes, usize::from(MAX_CODES));
    // The count starts afresh with the user.
    let refused = Err(FailureKind::NotApproved.into());
    (s.fake.replies.borrow_mut()).extend([code(), over(), code(), refused]);
    s.press();
    s.wait(3);
    assert!(s.drawn("qr-card"));
    s.wait(1);
    assert!(s.on_form());
}

/// Each end names its reason on the form.
#[gpui::test]
fn the_form_comes_back_with_the_reason(cx: &mut TestAppContext) {
    let mut s = Screen::start(cx, [Err(FailureKind::NoPhoneSignIn.into())]);
    s.wait(1);
    assert!(s.on_form());
    assert_eq!(s.error(), line(Key::ErrorNoPhoneSignIn));
    for (end, why) in ends() {
        s.fake.replies.borrow_mut().extend([code(), number(), end]);
        s.press();
        s.wait(2);
        assert!(s.number().is_some());
        s.wait(1);
        assert!(s.on_form());
        assert_eq!(s.error(), line(why));
    }
}

/// Edge: Escape goes back to the password, and what still comes is dropped;
/// a session that starts already is not lost.
#[gpui::test]
fn escape_goes_back_to_the_form(cx: &mut TestAppContext) {
    let mut s = Screen::start(cx, [code(), number()]);
    s.wait(1);
    s.fake.connecting.set(true);
    s.vcx.simulate_keystrokes("escape");
    assert!(s.drawn("qr-card"), "too late");
    s.fake.connecting.set(false);
    s.vcx.simulate_keystrokes("escape");
    assert!(s.on_form() && s.error().is_empty());
    s.wait(2);
    assert!(s.on_form());
    assert_eq!(s.calls().last().unwrap(), "cancel");
}

/// The smallest window at 200 %: the code fits in its width, and the keyboard
/// brings the way back into view.
#[gpui::test]
fn the_code_fits_the_smallest_window(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx, [code(), number()]);
    s.vcx.simulate_input("chat.example:8443");
    let window = size(px(320.), px(240.));
    s.vcx.simulate_resize(window);
    let view = s.view.clone();
    s.vcx
        .update(|window, cx| view.update(cx, |v, cx| v.open_qr_sign_in(window, cx)));
    s.wait(1);
    let card = s.vcx.debug_bounds("qr-card").unwrap();
    assert!(card.left() >= px(0.) && card.right() <= window.width);
    s.vcx.simulate_keystrokes("tab");
    s.vcx.run_until_parked();
    let back = s.vcx.debug_bounds("qr-sign-in-back-place").unwrap();
    assert!(back.top() >= px(0.) && back.bottom() <= window.height);
    // A button is pressed when the key comes up.
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    s.vcx.simulate_keystrokes("enter");
    s.vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    s.vcx.run_until_parked();
    assert!(s.on_form());
}

/// A certificate that needs an answer is asked about over the form; the code
/// comes after it.
#[gpui::test]
fn the_certificate_comes_first(cx: &mut TestAppContext) {
    let prompt = BackendStep::Certificate(CertPrompt {
        host: "chat.example:8443".into(),
        fingerprint: "aa:bb".into(),
        previous: None,
    });
    let mut s = Screen::start(
        cx,
        [Ok(prompt), code(), Err(FailureKind::NotApproved.into())],
    );
    s.wait(1);
    assert!(s.on_form());
    let view = s.view.clone();
    s.vcx
        .update(|window, cx| view.update(cx, |v, cx| v.trust_certificate(window, cx)));
    s.wait(1);
    assert!(s.drawn("qr-card"));
    assert_eq!(s.calls(), ["code chat.example:8443", "trust", "wait"]);
    s.wait(1);
    assert!(s.on_form());
}

#[gpui::test]
fn an_empty_address_is_asked_for(cx: &mut TestAppContext) {
    let mut s = Screen::open(cx, []);
    s.press();
    assert_eq!(s.error(), line(Key::HostRequired));
    assert!(s.calls().is_empty());
}

/// A session that ended for good leaves only its tab: the phone signs in to
/// that server, which closes it.
#[gpui::test]
fn an_ended_session_makes_room_for_the_phone(cx: &mut TestAppContext) {
    use owncord_client::types::{ConnectionState, TerminalReason};
    let mut s = Screen::open(cx, [Err(FailureKind::NoPhoneSignIn.into())]);
    let session = SessionId::new(7).unwrap();
    let models = s.models.clone();
    s.vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |servers, _| {
            servers.signed_in("chat.example:8443", "Home", session);
            let ended = ConnectionState::Terminal(TerminalReason::SessionReplaced);
            servers.set_state(session, &ended);
        });
    });
    s.vcx.simulate_input("chat.example:8443");
    s.press();
    assert_eq!(
        *s.fake.calls.borrow(),
        ["close 7", "code chat.example:8443"]
    );
}

/// What the signed-in computer shows.
const SHOWN: &str = "owncord-signin:add?v=1&h=chat.example%3A8443&c=AAAAAAAAAAAAAAAAAAAAAA";

fn confirm() -> Reply {
    Ok(BackendStep::Phone(PhoneStep::Confirm {
        number: PhoneNumber {
            number: "47".into(),
            username: "alice".into(),
        },
        host: "chat.example:8443".into(),
    }))
}

/// A phone, with its camera open over the form.
struct Phone {
    s: Screen,
    camera: ScannedCamera,
}

impl Phone {
    fn open(cx: &mut TestAppContext, replies: impl IntoIterator<Item = Reply>) -> Self {
        let mut s = Screen::open(cx, replies);
        let (camera, views) = ScannedCamera::new();
        *s.fake.sees.borrow_mut() = Some(views);
        s.vcx.update(|window, _| window.refresh());
        s.vcx.run_until_parked();
        s.press();
        Self { s, camera }
    }

    fn sees(&mut self, text: &str) {
        self.camera.sees(text, &mut self.s.vcx);
    }

    fn scans(&mut self) -> bool {
        (self.s.vcx).read_entity(&self.s.view, |v, _| v.scanner().is_some())
    }

    /// What the camera's screen says is wrong.
    fn wrong(&mut self) -> Option<SharedString> {
        let scanner = (self.s.vcx).read_entity(&self.s.view, |v, _| v.scanner())?;
        self.s.vcx.read_entity(&scanner, |s, _| s.says().0)
    }

    fn click(&mut self, name: &'static str) {
        let at = self.s.vcx.debug_bounds(name).unwrap();
        self.s.vcx.simulate_click(at.center(), Modifiers::default());
        self.s.vcx.run_until_parked();
    }

    /// Why the panel says it stopped.
    fn stopped(&mut self) -> Option<Vec<SharedString>> {
        (self.s.vcx).read_entity(&self.s.view, |v, cx| {
            let panel = v.qr_sign_in()?;
            panel.read(cx).stopped().map(<[_]>::to_vec)
        })
    }
}

#[gpui::test]
fn a_scanned_code_signs_this_phone_in(cx: &mut TestAppContext) {
    let session = SessionId::new(7).unwrap();
    let mut p = Phone::open(cx, [confirm(), connected(session)]);
    assert!(p.scans());
    p.sees(SHOWN);
    assert!(!p.scans() && p.s.drawn("qr-sign-in"));
    p.s.wait(3);
    // The account comes first: no number, and nobody waits for the computer.
    assert!(!p.s.drawn("qr-sign-in-number"));
    assert_eq!(p.s.calls().last().unwrap(), "scanned chat.example:8443");
    p.click("qr-sign-in-next-place");
    assert!(p.s.drawn("qr-sign-in-number") && !p.s.drawn("qr-sign-in-next-place"));
    assert_eq!(p.s.number().as_deref(), Some("47"));
    p.s.wait(1);
    assert_eq!(p.s.calls(), ["scanned chat.example:8443", "wait"]);
    let models = p.s.models.clone();
    p.s.vcx.read_entity(&models, |m, cx| {
        assert!(m.servers.read(cx).entry(session).is_some());
    });
    assert!(p.s.on_form());
}

/// A code that is not one to sign in with leaves the camera on.
#[gpui::test]
fn another_code_is_said_on_the_camera(cx: &mut TestAppContext) {
    let mut p = Phone::open(cx, []);
    for (text, why) in [
        ("https://example.com", Key::ScanOther),
        (
            "owncord-signin:ok?v=1&h=chat.example%3A8443&c=AAAAAAAAAAAAAAAAAAAAAA",
            Key::ScanWrongCode,
        ),
        (
            "owncord-signin:add?v=2&h=chat.example%3A8443&c=AAAAAAAAAAAAAAAAAAAAAA",
            Key::ScanNewer,
        ),
    ] {
        p.sees(text);
        assert_eq!(p.wrong(), Some(Text::new(why).resolve()), "{text}");
    }
    assert!(p.scans() && p.s.calls().is_empty());
    p.s.vcx.simulate_keystrokes("escape");
    p.s.vcx.run_until_parked();
    assert!(!p.scans() && p.s.on_form());
}

/// Each end stays on the panel with its reason, and the next scan starts
/// afresh.
#[gpui::test]
fn a_scanned_sign_in_says_why_it_stopped(cx: &mut TestAppContext) {
    let mut p = Phone::open(cx, [over()]);
    p.sees(SHOWN);
    p.s.wait(1);
    assert_eq!(p.stopped(), Some(line(Key::ScannedUsed)));
    for (end, why) in ends() {
        p.s.fake.replies.borrow_mut().extend([confirm(), end]);
        p.click("qr-sign-in-next-place");
        assert!(p.scans());
        p.sees(SHOWN);
        assert_eq!(p.stopped(), None);
        p.s.wait(1);
        p.click("qr-sign-in-next-place");
        p.s.wait(1);
        assert_eq!(p.stopped(), Some(line(why)));
        assert!(p.s.error().is_empty(), "said once");
    }
    // The camera gives way to the panel, and the panel to the form.
    p.click("qr-sign-in-next-place");
    p.s.vcx.simulate_keystrokes("escape");
    p.s.vcx.run_until_parked();
    assert!(!p.scans() && p.stopped().is_some());
    p.s.vcx.simulate_keystrokes("escape");
    p.s.vcx.run_until_parked();
    assert!(p.s.on_form());
}

/// Edge: whoever does not know the account goes back, and nothing waits for
/// the computer.
#[gpui::test]
fn cancel_leaves_the_account_alone(cx: &mut TestAppContext) {
    let mut p = Phone::open(cx, [confirm()]);
    p.sees(SHOWN);
    p.s.wait(1);
    p.click("qr-sign-in-back-place");
    assert!(p.s.on_form());
    assert_eq!(p.s.calls(), ["scanned chat.example:8443", "cancel"]);
}

/// The server's certificate is asked about over the panel, and the account
/// comes after it.
#[gpui::test]
fn a_scanned_server_shows_its_certificate_first(cx: &mut TestAppContext) {
    let prompt = || {
        Ok(BackendStep::Certificate(CertPrompt {
            host: "chat.example:8443".into(),
            fingerprint: "aa:bb".into(),
            previous: None,
        }))
    };
    let mut p = Phone::open(cx, [prompt(), prompt(), confirm()]);
    p.sees(SHOWN);
    p.s.wait(1);
    let view = p.s.view.clone();
    (p.s.vcx).update(|window, cx| view.update(cx, |v, cx| v.reject_certificate(window, cx)));
    p.s.vcx.run_until_parked();
    assert!(p.s.on_form());
    p.s.press();
    p.sees(SHOWN);
    p.s.wait(1);
    assert!(p.s.drawn("qr-sign-in"));
    (p.s.vcx).update(|window, cx| view.update(cx, |v, cx| v.trust_certificate(window, cx)));
    p.s.wait(1);
    assert!(p.s.drawn("qr-sign-in-next-place"));
    assert_eq!(p.s.calls().last().unwrap(), "trust");
    // The panel has the keyboard, so its way back works.
    p.s.vcx.simulate_keystrokes("escape");
    p.s.vcx.run_until_parked();
    assert!(p.s.on_form());
}

/// Edge: the answer to a scanned code never shows under a code shown here.
#[gpui::test]
fn an_account_nobody_scanned_ends_the_sign_in(cx: &mut TestAppContext) {
    let mut s = Screen::start(cx, [confirm()]);
    s.wait(1);
    assert!(s.on_form());
    assert_eq!(s.error(), line(Key::ErrorServer));
}
