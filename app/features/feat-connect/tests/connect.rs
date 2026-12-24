//! Sign-in screen interaction: the keyboard path through the form, the code
//! step and the "Signing out" wait, and the certificate prompt.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use feat_connect::import_card::ImportCard;
use feat_connect::register::FormError;
use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, ConnectView, ImportDone, ImportRowState, ImportServer,
    LaunchTask, RecoverForm, RegisterForm, Registrations, SavedFileNotice, SignInNote,
    SignInRequest, SignedInfo, Stage, StepFailure, StepTask,
};
use gpui::{
    App, AppContext as _, Entity, SharedString, Task, TestAppContext, VisualTestContext, px, size,
};
use owncord_client::flow::SecretStore;
use owncord_client::types::{
    ChannelId, ChannelKind, ChannelRow, DeltaGroup, DeltaKind, ExposeSecret, FailureKind,
    RegistrationMode, Rev, SavedDraft, SecretString, SessionId, Unreached, UnreadRow, UserId,
};
use owncord_client::{ProfileError, SavedServer, ServerHealth};
use owncord_ui::{DestinationRegistry, Key};
use owncord_viewmodel::{ComeBack, DraftKey, OnConnect, Route, TimeZone, ViewModels};

type LaunchReply = (Duration, Option<Result<BackendStep, StepFailure>>);

#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
    replies: RefCell<VecDeque<Result<BackendStep, StepFailure>>>,
    retry_delay: Duration,
    totp_delay: Duration,
    sign_in_delay: Duration,
    /// The session starts already: too late to cancel.
    connecting: Cell<bool>,
    /// How often an attempt was let go.
    let_go: Rc<std::cell::Cell<u32>>,
    servers: RefCell<Vec<SavedServer>>,
    notices: Vec<SavedFileNotice>,
    health: RefCell<HashMap<String, ServerHealth>>,
    /// (use_saved, remember, auto_login) of each sign-in.
    choices: RefCell<Vec<(bool, bool, bool)>>,
    /// What each sign-in of the launch answers, and after how long.
    launches: RefCell<HashMap<&'static str, VecDeque<LaunchReply>>>,
    /// The current client's servers the import offers.
    offer: RefCell<Vec<ImportServer>>,
    answered: std::cell::Cell<bool>,
    /// What the quiet question about registrations finds.
    registrations: std::cell::Cell<Option<Registrations>>,
    /// The addresses it was asked about.
    questions: RefCell<Vec<String>>,
    /// The certificates that need an answer, by address.
    certificates: RefCell<HashMap<String, CertPrompt>>,
    certificates_asked: RefCell<Vec<String>>,
    vouched: RefCell<Vec<String>>,
    /// Where remembered sign-ins are kept, and whether a file can be made.
    store: Cell<Option<SecretStore>>,
    no_files: Cell<bool>,
}

impl Fake {
    fn next(&self) -> Result<BackendStep, StepFailure> {
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(FailureKind::Server.into()))
    }

    fn reply(&self, cx: &mut App) -> StepTask {
        let r = self.next();
        if self.retry_delay.is_zero() {
            return Task::ready(r);
        }
        let timer = cx.background_executor().timer(self.retry_delay);
        cx.background_executor().spawn(async move {
            timer.await;
            r
        })
    }
}

struct Shared(Rc<Fake>);

impl ConnectBackend for Shared {
    fn sign_in(&self, req: SignInRequest, cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push(format!(
            "sign_in {} {} {}",
            req.address,
            req.username,
            req.password.expose_secret()
        ));
        self.0
            .choices
            .borrow_mut()
            .push((req.use_saved, req.remember, req.auto_login));
        let r = self.0.next();
        if self.0.sign_in_delay.is_zero() {
            return Task::ready(r);
        }
        let timer = cx.background_executor().timer(self.0.sign_in_delay);
        cx.background_executor().spawn(async move {
            timer.await;
            r
        })
    }
    fn letting_go(&self) -> Box<dyn FnOnce(&mut App)> {
        let count = Rc::clone(&self.0.let_go);
        Box::new(move |_| count.set(count.get() + 1))
    }
    fn come_back(
        &self,
        key: &str,
        user: Option<owncord_client::types::UserId>,
        cx: &mut App,
    ) -> StepTask {
        self.0
            .calls
            .borrow_mut()
            .push(format!("come_back {key} {}", user.map_or(0, |u| u.get())));
        self.0.reply(cx)
    }
    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask {
        self.0
            .calls
            .borrow_mut()
            .push(format!("totp {}", code.expose_secret()));
        let r = self.0.next();
        if self.0.totp_delay.is_zero() {
            return Task::ready(r);
        }
        let timer = cx.background_executor().timer(self.0.totp_delay);
        cx.background_executor().spawn(async move {
            timer.await;
            r
        })
    }
    fn look_up(&self, address: &str, cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push(format!("look_up {address}"));
        self.0.reply(cx)
    }
    fn registrations(&self, address: &str, _cx: &mut App) -> Task<Option<Registrations>> {
        self.0.questions.borrow_mut().push(address.to_owned());
        Task::ready(self.0.registrations.get())
    }
    fn register(&self, form: RegisterForm, cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push(format!(
            "register{} {} {} {} {}",
            if form.keep.remember { " (kept)" } else { "" },
            form.address,
            form.username,
            form.password.expose_secret(),
            form.invite.as_ref().map_or("-", |i| i.expose_secret())
        ));
        self.0.reply(cx)
    }
    fn recover(&self, form: RecoverForm, cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push(format!(
            "recover {} {} {} {}",
            form.address,
            form.username,
            form.secret.expose_secret(),
            form.new_password.expose_secret()
        ));
        self.0.reply(cx)
    }
    fn certificate(&self, address: &str, _cx: &mut App) -> Task<Option<CertPrompt>> {
        self.0.certificates_asked.borrow_mut().push(address.into());
        Task::ready(self.0.certificates.borrow().get(address).cloned())
    }
    fn vouch(&self, invite: &owncord_client::platform::deep_link::InviteInput) {
        if let (Some(host), Some(cert)) = (&invite.host, &invite.cert) {
            let said = format!("{} {}", host.as_str(), cert.as_str().split_at(5).0);
            self.0.vouched.borrow_mut().push(said);
        }
    }
    fn secret_store(&self, _cx: &mut App) -> Task<Option<SecretStore>> {
        Task::ready(self.0.store.get())
    }
    fn keep_in_files(&self, _cx: &mut App) -> Task<Option<SecretStore>> {
        self.0.calls.borrow_mut().push("keep in files".into());
        if !self.0.no_files.get() {
            self.0.store.set(Some(SecretStore::Files));
        }
        Task::ready(self.0.store.get())
    }
    fn trust_offered(&self, shown: &CertPrompt, _cx: &mut App) -> StepTask {
        self.0.certificates.borrow_mut().clear();
        let calls = &self.0.calls;
        calls
            .borrow_mut()
            .push(format!("trust offered {}", shown.fingerprint));
        Task::ready(Ok(BackendStep::Trusted))
    }
    fn trust_certificate(&self, fingerprint: SharedString, cx: &mut App) -> StepTask {
        self.0
            .calls
            .borrow_mut()
            .push(format!("trust {fingerprint}"));
        let _ = cx;
        Task::ready(self.0.next())
    }
    fn retry_connect(&self, cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push("retry".into());
        self.0.reply(cx)
    }
    fn abandon(&self, _cx: &mut App) {
        self.0.calls.borrow_mut().push("abandon".into());
    }
    fn cancel(&self, _cx: &mut App) -> bool {
        self.0.calls.borrow_mut().push("cancel".into());
        !self.0.connecting.get()
    }
    fn edit_server(
        &self,
        key: &str,
        name: &str,
        address: &str,
        _cx: &mut App,
    ) -> Result<String, ProfileError> {
        let now = address.trim().to_lowercase();
        let mut servers = self.0.servers.borrow_mut();
        if now != key && servers.iter().any(|s| s.key == now) {
            return Err(ProfileError::Duplicate);
        }
        let entry = servers.iter_mut().find(|s| s.key == key).unwrap();
        let username = entry.username.clone();
        *entry = SavedServer {
            address: now.clone(),
            ..saved(&now, name, &username)
        };
        Ok(now)
    }
    fn saved_servers(&self) -> Vec<SavedServer> {
        self.0.servers.borrow().clone()
    }
    fn forget_server(&self, key: &str, _cx: &mut App) {
        self.0.calls.borrow_mut().push(format!("forget {key}"));
        self.0.servers.borrow_mut().retain(|s| s.key != key);
    }
    fn saved_file_notices(&self) -> Vec<SavedFileNotice> {
        self.0.notices.clone()
    }
    fn check_health(&self, address: &str, _cx: &mut App) -> Task<ServerHealth> {
        Task::ready(
            self.0
                .health
                .borrow()
                .get(address)
                .copied()
                .unwrap_or(ServerHealth::Untrusted),
        )
    }
    fn set_auto_login(&self, key: &str, on: bool) -> bool {
        let mut servers = self.0.servers.borrow_mut();
        let Some(s) = servers.iter_mut().find(|s| s.key == key) else {
            return false;
        };
        s.auto_login = on && s.remembered.is_some();
        s.auto_login
    }
    fn launch_servers(&self) -> Vec<String> {
        let servers = self.0.servers.borrow();
        let auto = servers.iter().filter(|s| s.auto_login);
        auto.map(|s| s.key.clone()).collect()
    }
    fn launch(&self, key: &str, cx: &mut App) -> LaunchTask {
        self.0.calls.borrow_mut().push(format!("launch {key}"));
        let mut launches = self.0.launches.borrow_mut();
        let (wait, reply) =
            (launches.get_mut(key).and_then(VecDeque::pop_front)).unwrap_or((Duration::ZERO, None));
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            reply
        })
    }
    fn import_offer(&self, _cx: &mut App) -> Task<Vec<ImportServer>> {
        Task::ready(self.0.offer.borrow().clone())
    }
    fn import_answered(&self) -> bool {
        self.0.answered.get()
    }
    fn import_now(&self, _cx: &mut App) -> Option<ImportDone> {
        self.0.answered.set(true);
        let mut servers = self.0.servers.borrow_mut();
        let rows = self
            .0
            .offer
            .borrow()
            .iter()
            .map(|o| {
                let state = if servers.iter().any(|s| s.key == o.key.as_ref()) {
                    ImportRowState::AlreadyHere
                } else {
                    servers.push(saved(&o.key, &o.name, ""));
                    ImportRowState::Imported
                };
                (o.clone(), state)
            })
            .collect();
        Some(ImportDone {
            rows,
            pins_missed: false,
            settings: 0,
        })
    }
    fn decline_import(&self) {
        self.0.answered.set(true);
    }
    fn add_server(&self, name: &str, address: &str) -> Result<String, ProfileError> {
        let key = address.trim().to_lowercase();
        if self.0.servers.borrow().iter().any(|s| s.key == key) {
            return Err(ProfileError::Duplicate);
        }
        self.0.servers.borrow_mut().push(saved(&key, name, ""));
        Ok(key)
    }
}

fn saved(key: &str, name: &str, username: &str) -> SavedServer {
    SavedServer {
        key: key.into(),
        address: format!("{key}:8443"),
        name: name.into(),
        username: username.into(),
        last_connected: None,
        accounts: Vec::new(),
        remembered: None,
        auto_login: false,
        external_content: None,
        own_name: String::new(),
        icon: None,
        epoch: None,
    }
}

fn session() -> SessionId {
    SessionId::new(7).unwrap()
}

fn connected() -> BackendStep {
    BackendStep::Connected(SignedInfo {
        waiting: false,
        notes: Vec::new(),
        session: session(),
        server: "chat.example:8443".into(),
        user_name: Some("alice".into()),
        user: None,
        last_channel: None,
        drafts: Vec::new(),
    })
}

/// The app without a window: the launch signs in to its servers.
fn launch(cx: &mut TestAppContext, fake: Rc<Fake>) -> (Entity<ViewModels>, Rc<dyn ConnectBackend>) {
    owncord_ui::testing::init(cx);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let backend: Rc<dyn ConnectBackend> = Rc::new(Shared(fake));
    cx.update(|cx| {
        let registry = &mut DestinationRegistry::default();
        feat_connect::register(registry, models.clone(), Rc::clone(&backend), cx);
    });
    (models, backend)
}

fn open(
    cx: &mut TestAppContext,
    fake: Rc<Fake>,
) -> (Entity<ConnectView>, Entity<ViewModels>, VisualTestContext) {
    let (models, backend) = launch(cx, fake);
    let m = models.clone();
    let (view, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ConnectView::new(backend, m, w, cx))
        });
    (view, models, vcx)
}

fn stage(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> Stage {
    vcx.read_entity(view, |v, _| v.flow().stage().clone())
}

#[gpui::test]
fn the_keyboard_path_signs_in_through_the_code_step_and_a_sign_out_wait(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        retry_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::NeedsTotp),
        Ok(BackendStep::SigningOut),
        Ok(connected()),
    ]);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));

    // The address field has focus; Tab moves through the form, Enter submits.
    vcx.simulate_input("chat.example:8443");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("hunter2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().first().map(String::as_str),
        Some("sign_in chat.example:8443 alice hunter2")
    );
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);

    // The code field has focus now.
    vcx.simulate_input("123456");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::SigningOut);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("retry")
    );

    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    let (route, user) = vcx.read_entity(&models, |m, cx| {
        (
            m.navigator.read(cx).main(),
            m.servers
                .read(cx)
                .active()
                .and_then(|e| e.user_name.clone()),
        )
    });
    assert_eq!(route, Route::Server { session: session() });
    assert_eq!(user.as_deref(), Some("alice"));
}

#[gpui::test]
fn escape_leaves_the_code_step_and_an_empty_form_does_not_submit(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(fake.calls.borrow().is_empty());
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(owncord_ui::Key::HostRequired)
    );

    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    vcx.simulate_keystrokes("escape");
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("abandon")
    );
}

#[gpui::test]
fn the_certificate_prompt_trusts_or_refuses(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let prompt = CertPrompt {
        host: "chat.example:8443".into(),
        fingerprint: "AA:BB".into(),
        previous: None,
    };
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::Certificate(prompt.clone())),
        Ok(BackendStep::Certificate(prompt)),
        Ok(connected()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    // Escape refuses (the overlay has focus).
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(owncord_ui::Key::CertNotAccepted)
    );

    vcx.update(|w, cx| view.update(cx, |v, cx| v.submit(w, cx)));
    vcx.run_until_parked();
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("trust AA:BB"),
        "the certificate shown is the one trusted"
    );
}

/// A sign-out that does not finish: the "Signing out" wait gives up after
/// a bounded number of tries, forgets the pending sign-in and shows the
/// form with an error.
#[gpui::test]
fn a_sign_out_that_does_not_finish_stops_the_wait(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies
        .borrow_mut()
        .extend((0..feat_connect::MAX_SIGN_OUT_WAITS).map(|_| Ok(BackendStep::SigningOut)));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    let calls = fake.calls.borrow().clone();
    let retries = calls.iter().filter(|c| *c == "retry").count();
    assert_eq!(retries, usize::from(feat_connect::MAX_SIGN_OUT_WAITS) - 1);
    assert_eq!(calls.last().map(String::as_str), Some("abandon"));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(owncord_ui::Key::ErrorSessionFailed)
    );
}

fn sign_in_by_keyboard(vcx: &mut VisualTestContext) {
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

/// Enter as a key press and release: the kit's buttons activate on the
/// release.
fn press_enter(vcx: &mut VisualTestContext) {
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
}

fn totp_calls(fake: &Fake) -> usize {
    fake.calls
        .borrow()
        .iter()
        .filter(|c| c.starts_with("totp"))
        .count()
}

/// UI-02: six digits submit themselves once typing rests, once; Enter while the
/// code is checked does not send it again, and a recovery code waits for
/// Enter.
#[gpui::test]
fn a_six_digit_code_submits_itself_once(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        totp_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::NeedsTotp),
        Err(FailureKind::InvalidCredentials.into()),
        Ok(connected()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);

    vcx.simulate_input("12345");
    vcx.run_until_parked();
    assert_eq!(totp_calls(&fake), 0, "five digits wait");
    vcx.simulate_input("6");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Verifying);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(totp_calls(&fake), 1, "Enter while verifying sends nothing");
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);

    // A recovery code never passes through six digits; it waits for Enter.
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| v.set_code_for_test("", w, cx));
    });
    vcx.simulate_input("abcde-12345");
    vcx.run_until_parked();
    assert_eq!(totp_calls(&fake), 1);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("totp abcde-12345")
    );
}

/// UI-03 and TLS-5: a changed certificate opens with Disconnect focused, so
/// Enter refuses it; Accept does nothing until the tick box is ticked.
#[gpui::test]
fn a_changed_certificate_needs_the_tick_box(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let prompt = CertPrompt {
        host: "chat.example:8443".into(),
        fingerprint: "bb:bb".into(),
        previous: Some("aa:aa".into()),
    };
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::Certificate(prompt.clone())),
        Ok(BackendStep::Certificate(prompt)),
        Ok(connected()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    let card = vcx
        .read_entity(&view, |v, _| v.certificate_card())
        .expect("prompt shown");
    assert!(vcx.update(|w, cx| card.read(cx).safe_button_focused(w)));
    press_enter(&mut vcx);
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(owncord_ui::Key::CertNotAccepted)
    );
    assert!(
        vcx.read_entity(&view, |v, _| v.certificate_card())
            .is_none()
    );

    vcx.update(|w, cx| view.update(cx, |v, cx| v.submit(w, cx)));
    vcx.run_until_parked();
    let card = vcx
        .read_entity(&view, |v, _| v.certificate_card())
        .expect("prompt shown again");
    vcx.update(|w, cx| card.update(cx, |c, cx| c.accept(w, cx)));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert!(
        !fake.calls.borrow().iter().any(|c| c.starts_with("trust")),
        "nothing is trusted before the tick box"
    );
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));

    vcx.update(|_, cx| card.update(cx, |c, cx| c.set_checked(true, cx)));
    vcx.update(|w, cx| card.update(cx, |c, cx| c.accept(w, cx)));
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("trust bb:bb")
    );
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
}

/// UI-01: picking a saved server fills the form and focuses the password;
/// removing one asks first, and Cancel keeps it.
#[gpui::test]
fn a_saved_server_fills_the_form_and_removal_asks_first(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([saved("home", "Home", "alice"), saved("work", "Work", "")]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("home", w, cx)));
    let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), user.as_ref()), ("home:8443", "alice"));
    vcx.simulate_input("pw");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().first().map(String::as_str),
        Some("sign_in home:8443 alice pw"),
        "the password field had the focus"
    );

    vcx.update(|w, cx| view.update(cx, |v, cx| v.ask_remove_server("work", w, cx)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 2);
    vcx.simulate_input("x");
    let (host, _) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(
        host.as_ref(),
        "home:8443x",
        "Escape gave the focus back to the form"
    );
    vcx.update(|w, cx| view.update(cx, |v, cx| v.remove_server("work", w, cx)));
    vcx.run_until_parked();
    let keys: Vec<String> = vcx.read_entity(&view, |v, _| {
        v.saved_servers().iter().map(|s| s.key.clone()).collect()
    });
    assert_eq!(keys, vec!["home".to_owned()]);
}

/// UI-01: Add Server keeps the dialog open with the reason when the list
/// refuses, and picks the new server when it is added.
#[gpui::test]
fn add_server_reports_a_duplicate_and_picks_a_new_one(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(saved("home", "Home", "alice"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_add_server(w, cx)));
    // The name field has the focus.
    vcx.simulate_input("Again");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("home");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 1);

    vcx.simulate_keystrokes("backspace backspace backspace backspace");
    vcx.simulate_input("lab");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 2);
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.selected_server().map(str::to_owned)),
        Some("lab".to_owned())
    );
    let (host, _) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(host.as_ref(), "lab:8443");
}

/// Pins that could not be read keep sign-in off, and the screen says why.
#[gpui::test]
fn unreadable_pins_keep_sign_in_off(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        notices: vec![SavedFileNotice::PinsUnreadable("/data/pins.json".into())],
        ..Fake::default()
    });
    let (_view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(fake.calls.borrow().is_empty(), "nothing was sent");
}

/// Unreadable saved voice keys only turn voice off: sign-in still goes out.
#[gpui::test]
fn unreadable_voice_keys_leave_sign_in_on(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        notices: vec![SavedFileNotice::VoicePinsUnreadable(
            "/data/identity_pins.json".into(),
        )],
        ..Fake::default()
    });
    let (_view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("u");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(fake.calls.borrow().len(), 1, "sign-in was sent");
}

/// UI-02: six digits are sent once typing rests, so a recovery code that
/// starts with six digits is not cut short; it waits for Enter.
#[gpui::test]
fn a_code_is_sent_once_typing_rests(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let wrong = || Err(FailureKind::InvalidCredentials.into());
    fake.replies
        .borrow_mut()
        .extend([Ok(BackendStep::NeedsTotp), wrong(), wrong()]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    for (text, key) in [("chat.example", "tab"), ("alice", "tab"), ("pw", "enter")] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes(key);
    }
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    vcx.simulate_input("123456");
    vcx.executor().advance_clock(Duration::from_millis(300));
    vcx.simulate_input("78ab");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(calls(&fake).len(), 1, "only the password step");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(calls(&fake)[1], "totp 12345-678ab");

    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("654321");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert_eq!(calls(&fake)[2], "totp 654321");
}

/// UI-01: each saved server row shows its health once the check answers,
/// and checks again on the slower schedule.
#[gpui::test]
fn saved_servers_show_their_health(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([saved("home", "Home", "alice"), saved("work", "Work", "")]);
    fake.health.borrow_mut().insert(
        "home:8443".into(),
        ServerHealth::Up {
            online: Some(3),
            latency: Duration::from_millis(42),
        },
    );
    fake.health
        .borrow_mut()
        .insert("work:8443".into(), ServerHealth::Unreachable);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let line = |vcx: &mut VisualTestContext, key: &str| {
        vcx.read_entity(&view, |v, _| v.health_line(key).map(|s| s.to_string()))
    };
    assert_eq!(line(&mut vcx, "home").as_deref(), Some("3 online · 42 ms"));
    assert_eq!(line(&mut vcx, "work").as_deref(), Some("Unreachable"));
    assert!(vcx.debug_bounds("health-home").is_some());

    fake.health
        .borrow_mut()
        .insert("work:8443".into(), ServerHealth::Degraded);
    vcx.executor().advance_clock(Duration::from_secs(16));
    vcx.run_until_parked();
    assert_eq!(line(&mut vcx, "work").as_deref(), Some("Having problems"));
}

fn remembered(key: &str, name: &str, username: &str, auto_login: bool) -> SavedServer {
    SavedServer {
        remembered: owncord_client::types::UserId::new(7),
        auto_login,
        ..saved(key, name, username)
    }
}

/// UI-01: a server with a remembered password signs in with an empty
/// password field, the tick boxes follow the server, and Auto connect
/// ticks Remember password while clearing Remember clears Auto connect.
#[gpui::test]
fn a_remembered_server_signs_in_without_typing(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        remembered("home", "Home", "alice", false),
        saved("work", "Work", "bob"),
    ]);
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("home", w, cx)));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.login_choices()),
        (true, false)
    );
    assert!(vcx.read_entity(&view, |v, cx| v.uses_saved_password(cx)));
    assert!(vcx.debug_bounds("password-saved").is_some());
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_auto_login(true, cx)));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(*fake.choices.borrow(), [(true, true, true)]);
    assert_eq!(
        fake.calls.borrow().first().map(String::as_str),
        Some("sign_in home:8443 alice "),
        "no password left the form"
    );

    vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("work", w, cx)));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.login_choices()),
        (false, false)
    );
    assert!(!vcx.read_entity(&view, |v, cx| v.uses_saved_password(cx)));
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.set_auto_login(true, cx);
            v.set_remember(false, cx);
        })
    });
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.login_choices()),
        (false, false)
    );
}

/// Edge case: the session's first deltas come before its server tab. The
/// tab shows their mentions as soon as it is there.
#[gpui::test]
fn mentions_that_came_before_the_tab_show_on_it(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(remembered("home", "Home", "alice", false));
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    let channel = ChannelId::new(1).unwrap();
    let row = ChannelRow {
        id: channel,
        name: "general".into(),
        kind: ChannelKind::Text,
        category_id: None,
        category: None,
        category_position: 0,
        position: 1,
        topic: None,
        can_send: None,
        can_delete_others: None,
        can_pin: None,
        can_react: None,
        can_attach: Some(true),
        can_bypass_slow_mode: None,
        slow_mode: 0,
        text_chat: None,
        nsfw: false,
        private: false,
        nsfw_acknowledged: false,
        voice: owncord_client::types::VoiceRules::default(),
        notification_default: owncord_client::types::NotificationLevel::Unset,
        forum: None,
    };
    let mut unread = UnreadRow::default();
    unread.unread = 3;
    unread.mentions = 2;
    let first = vec![
        DeltaKind::ChannelTreeChanged {
            channels: vec![std::sync::Arc::new(row)].into(),
        },
        DeltaKind::UnreadChanged { channel, unread },
    ];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(1), first), cx)
        });
    });
    vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("home", w, cx)));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let tab = vcx.update(|_, cx| {
        let e = models.read(cx).servers.read(cx).entry(session()).cloned();
        e.map(|e| (e.unread, e.mentions))
    });
    assert_eq!(tab, Some((true, 2)));
}

/// The drafts the account's last session left are in place when the server
/// opens, so the first composer shown can take its own back.
#[gpui::test]
fn kept_drafts_are_there_when_the_server_opens(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let channel = ChannelId::new(3).unwrap();
    let draft = SavedDraft {
        text: "half a thought".into(),
        ..SavedDraft::default()
    };
    let BackendStep::Connected(info) = connected() else {
        panic!("connected() signs in");
    };
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::Connected(SignedInfo {
            waiting: false,
            drafts: vec![(channel, draft)],
            ..info
        })));
    let (_, models, mut vcx) = open(cx, Rc::clone(&fake));
    let seen = Rc::new(RefCell::new(None));
    let _watch = vcx.update(|_, cx| {
        let nav = models.read(cx).navigator.clone();
        let (models, seen) = (models.clone(), Rc::clone(&seen));
        cx.observe(&nav, move |_, cx| {
            let key = DraftKey {
                session: session(),
                channel,
            };
            let text = models.read(cx).drafts.read(cx).get(key).to_owned();
            seen.borrow_mut().get_or_insert(text);
        })
    });
    sign_in_by_keyboard(&mut vcx);
    vcx.run_until_parked();
    assert_eq!(seen.borrow().as_deref(), Some("half a thought"));
}

/// UI-01: typing a password stops the saved password from being used; the
/// row menu can turn Auto connect off.
#[gpui::test]
fn a_typed_password_wins_and_the_menu_turns_auto_connect_off(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(remembered("home", "Home", "alice", true));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("auto-login-home").is_some());

    vcx.update(|w, cx| view.update(cx, |v, cx| v.pick_server("home", w, cx)));
    vcx.simulate_input("x");
    assert!(
        !vcx.read_entity(&view, |v, cx| v.uses_saved_password(cx)),
        "a typed password wins"
    );
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_server_auto_login("home", false, cx)));
    assert!(!fake.servers.borrow()[0].auto_login);
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.login_choices()),
        (true, false)
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("auto-login-home").is_none());
}

fn offered(key: &str, name: &str) -> ImportServer {
    ImportServer {
        key: key.to_owned().into(),
        name: name.to_owned().into(),
        address: format!("{key}:8443").into(),
    }
}

fn card(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> ImportCard {
    vcx.read_entity(view, |v, _| v.import_card().clone())
}

/// UI-34: a first start with no saved servers offers the import once; Not
/// now closes it for good and leaves the link; the link brings it back,
/// and an import lists the servers and marks each row.
#[gpui::test]
fn a_first_start_offers_the_import_once_and_the_link_brings_it_back(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        offer: RefCell::new(
            (0..7)
                .map(|i| offered(&format!("s{i}.example"), &format!("Server {i}")))
                .collect(),
        ),
        ..Fake::default()
    });
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(card(&view, &mut vcx), ImportCard::Offer);
    assert!(vcx.debug_bounds("import-card").is_some());
    assert!(vcx.debug_bounds("import-link").is_none());

    view.update(&mut vcx, |v, cx| v.decline_import(cx));
    vcx.run_until_parked();
    assert!(fake.answered.get());
    assert_eq!(card(&view, &mut vcx), ImportCard::Hidden);
    assert!(vcx.debug_bounds("import-card").is_none());
    assert!(vcx.debug_bounds("import-link").is_some());

    view.update(&mut vcx, |v, cx| v.open_import(cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("import-card").is_some());
    view.update_in(&mut vcx, |v, window, cx| v.import_now(window, cx));
    vcx.run_until_parked();
    let ImportCard::Done(done) = card(&view, &mut vcx) else {
        panic!("the result shows");
    };
    assert_eq!(done.count(ImportRowState::Imported), 7);
    assert!(vcx.debug_bounds("import-done").is_some());
    assert!(vcx.debug_bounds("import-row-s0.example").is_some());
    let listed = vcx.read_entity(&view, |v, _| v.saved_servers().len());
    assert_eq!(listed, 7);

    view.update(&mut vcx, |v, cx| v.close_import(cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("import-done").is_none());
}

/// With saved servers, or once answered, the card stays closed; the link
/// is there while the current client has servers.
#[gpui::test]
fn saved_servers_keep_the_card_closed_but_leave_the_link(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        offer: RefCell::new(vec![offered("home.example", "Home")]),
        ..Fake::default()
    });
    fake.servers
        .borrow_mut()
        .push(saved("home.example", "Home", "alice"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(card(&view, &mut vcx), ImportCard::Hidden);
    assert!(vcx.debug_bounds("import-link").is_some());

    view.update_in(&mut vcx, |v, window, cx| {
        v.open_import(cx);
        v.import_now(window, cx);
    });
    let ImportCard::Done(done) = card(&view, &mut vcx) else {
        panic!("the result shows");
    };
    assert_eq!(done.count(ImportRowState::AlreadyHere), 1);

    let none = Rc::new(Fake::default());
    let (view, _, mut vcx) = open(cx, none);
    vcx.run_until_parked();
    assert_eq!(card(&view, &mut vcx), ImportCard::Hidden);
    assert!(vcx.debug_bounds("import-link").is_none());
}

/// An import keeps what the user typed in the form.
#[gpui::test]
fn an_import_keeps_a_typed_form(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        offer: RefCell::new(vec![offered("home.example", "Home")]),
        ..Fake::default()
    });
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    vcx.simulate_input("typed.example");
    view.update_in(&mut vcx, |v, window, cx| v.import_now(window, cx));
    vcx.run_until_parked();
    let (host, selected) = vcx.read_entity(&view, |v, cx| {
        (v.form_values(cx).0, v.selected_server().map(str::to_owned))
    });
    assert_eq!(host.as_ref(), "typed.example");
    assert_eq!(selected, None);
}

fn takes(mode: RegistrationMode) -> Option<Registrations> {
    Some(Registrations {
        mode,
        retention_days: Some(30),
    })
}

fn calls(fake: &Fake) -> Vec<String> {
    let mut calls = fake.calls.borrow().clone();
    calls.retain(|c| c != "abandon" && c != "cancel");
    calls
}

fn error_lines(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(view, |v, _| {
        v.flow()
            .error_lines()
            .iter()
            .map(ToString::to_string)
            .collect()
    })
}

/// Opens the register dialog, fills it and submits.
fn register(view: &Entity<ConnectView>, vcx: &mut VisualTestContext, fields: [&str; 4]) {
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_register(w, cx)));
    let dialog = vcx
        .read_entity(view, |v, _| v.register_dialog())
        .expect("the dialog opened");
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.fill(fields, w, cx)));
    vcx.run_until_parked();
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.submit(w, cx)));
    vcx.run_until_parked();
}

fn dialog_open(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> bool {
    vcx.read_entity(view, |v, _| {
        v.register_dialog().is_some() || v.recover_dialog().is_some()
    })
}

/// UI-44: the link opens the dialog with the form's address and the focus on
/// the username; a pasted invite link is sent as its code, and the account
/// signs in.
#[gpui::test]
fn registering_with_a_pasted_invite_link_signs_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("chat.example");
    vcx.run_until_parked();
    let link = vcx.debug_bounds("register-link").expect("the link");
    vcx.simulate_click(link.center(), gpui::Modifiers::default());
    vcx.run_until_parked();
    assert!(dialog_open(&view, &mut vcx));
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("long enough");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("owncord://invite/ABCDEF0123456789");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake),
        ["register chat.example alice long enough abcdef0123456789"]
    );
    assert!(!dialog_open(&view, &mut vcx));
    let route = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).main());
    assert_eq!(route, Route::Server { session: session() });
}

/// Wrong input stays in the dialog and nothing is sent; each problem names
/// its field.
#[gpui::test]
fn a_wrong_register_form_sends_nothing(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    register(&view, &mut vcx, ["", "alice", "long enough", "abc123"]);
    let dialog = vcx
        .read_entity(&view, |v, _| v.register_dialog())
        .expect("stays open");
    let mut submit = |fields: [&str; 4]| {
        vcx.update(|w, cx| dialog.update(cx, |d, cx| d.fill(fields, w, cx)));
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        vcx.update(|w, cx| dialog.update(cx, |d, cx| d.submit(w, cx)));
        vcx.read_entity(&dialog, |d, _| d.error())
    };
    let field = |k| Some(FormError::Field(k));
    assert_eq!(submit(["", "a", "", ""]), field(Key::HostRequired));
    assert_eq!(submit(["h", "", "", ""]), field(Key::UsernameRequired));
    assert!(matches!(
        submit(["h", "a", "", ""]),
        Some(FormError::Username(_))
    ));
    assert_eq!(submit(["h", "alice", "", ""]), field(Key::PasswordRequired));
    assert_eq!(
        submit(["h", "alice", "short", ""]),
        Some(FormError::PasswordTooShort)
    );
    assert_eq!(
        submit(["h", "alice", "long enough", " "]),
        field(Key::InviteRequired)
    );
    assert!(calls(&fake).is_empty());
}

/// Edge case: a server not seen before. The dialog asks how it takes
/// registrations first, which shows its certificate over the dialog; the
/// form goes out only after the certificate is trusted, and refusing it
/// keeps the dialog.
#[gpui::test]
fn a_new_servers_certificate_is_asked_over_the_dialog(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let prompt = CertPrompt {
        host: "h:8443".into(),
        fingerprint: "AA".into(),
        previous: None,
    };
    let found = takes(RegistrationMode::Open).unwrap();
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::Certificate(prompt.clone())),
        Ok(BackendStep::Certificate(prompt)),
        Ok(BackendStep::Registrations(found)),
        Ok(BackendStep::PendingApproval),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    assert_eq!(calls(&fake), ["look_up h"]);
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    let dialog = vcx
        .read_entity(&view, |v, _| v.register_dialog())
        .expect("the dialog is still there");
    assert!(vcx.debug_bounds("dialog-error").is_some());

    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.submit(w, cx)));
    vcx.run_until_parked();
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake),
        [
            "look_up h",
            "look_up h",
            "trust AA",
            "register h alice long enough -"
        ]
    );
    assert!(vcx.read_entity(&dialog, |d, _| d.is_received()));
    assert!(vcx.debug_bounds("register-notice").is_some());
}

/// Edge case: the answer to a registration is lost. The dialog makes way for
/// the sign-in form, filled in, which says it is not sure.
#[gpui::test]
fn a_lost_registration_answer_leads_to_the_sign_in_form(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Open));
    fake.replies
        .borrow_mut()
        .push_back(Err(FailureKind::Unconfirmed.into()));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    assert!(!dialog_open(&view, &mut vcx));
    let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), user.as_ref()), ("h", "alice"));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(Key::ErrorRegisterUnconfirmed)
    );
    assert!(vcx.debug_bounds("register-link").is_some());
}

/// Edge case: the fields change while a registration runs and its answer is
/// lost. The sign-in form gets the server and name that were sent.
#[gpui::test]
fn a_lost_answer_fills_the_form_with_what_was_sent(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        retry_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.registrations.set(takes(RegistrationMode::Open));
    fake.replies
        .borrow_mut()
        .push_back(Err(FailureKind::Unconfirmed.into()));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    let dialog = vcx
        .read_entity(&view, |v, _| v.register_dialog())
        .expect("held while the step runs");
    let other = ["other", "bob", "long enough", ""];
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.fill(other, w, cx)));
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert!(!dialog_open(&view, &mut vcx));
    let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), user.as_ref()), ("h", "alice"));
}

/// A pasted link that names its server brings the address along; an address
/// typed after it stays.
#[gpui::test]
fn an_invite_link_brings_its_server(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let link = "owncord://invite/abcdef0123456789?host=friends.example%3A8443";
    register(&view, &mut vcx, ["h", "alice", "long enough", link]);
    let dialog = vcx
        .read_entity(&view, |v, _| v.register_dialog())
        .expect("stays open");
    let again = ["lan.example", "alice", "long enough", link];
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.fill(again, w, cx)));
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.submit(w, cx)));
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake),
        [
            "register friends.example:8443 alice long enough abcdef0123456789",
            "register lan.example alice long enough abcdef0123456789"
        ]
    );
}

/// The keyboard still reaches the dialog when the field that had the focus
/// goes: a server that turns out closed, and a registration that waits.
#[gpui::test]
fn a_field_that_goes_leaves_the_keyboard_in_the_dialog(cx: &mut TestAppContext) {
    for (mode, reply) in [
        (RegistrationMode::Closed, None),
        (RegistrationMode::Open, Some(BackendStep::PendingApproval)),
    ] {
        let fake = Rc::new(Fake::default());
        fake.registrations.set(takes(mode));
        fake.replies.borrow_mut().extend(reply.map(Ok));
        let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
        vcx.simulate_input("chat.example");
        vcx.update(|w, cx| view.update(cx, |v, cx| v.open_register(w, cx)));
        vcx.simulate_input("alice");
        vcx.simulate_keystrokes("tab");
        vcx.simulate_input("long enough");
        vcx.run_until_parked();
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("register-notice").is_some(), "{mode:?}");
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(!dialog_open(&view, &mut vcx), "{mode:?}");
    }
}

/// A dialog stays while its step runs and shows the server's own words when
/// it is refused; Escape then closes it and its error goes along.
#[gpui::test]
fn a_dialog_stays_while_its_step_runs(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        retry_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.registrations.set(takes(RegistrationMode::Closed));
    fake.replies.borrow_mut().push_back(Err(StepFailure {
        kind: FailureKind::InvalidInput,
        said: Some(owncord_client::RefusalText {
            message: Some("this password is too common".into()),
            ..Default::default()
        }),
    }));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    assert!(calls(&fake).is_empty(), "closed: nothing to send");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!dialog_open(&view, &mut vcx));

    fake.registrations.set(takes(RegistrationMode::Open));
    register(&view, &mut vcx, ["h", "alice", "long enough", ""]);
    assert!(vcx.read_entity(&view, |v, _| v.flow().is_busy()));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(dialog_open(&view, &mut vcx), "held while the step runs");
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert_eq!(
        error_lines(&view, &mut vcx),
        ["This password is too common"]
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!dialog_open(&view, &mut vcx));
    assert!(error_lines(&view, &mut vcx).is_empty());
}

/// UI-45: recovery needs an address on the form, takes the server and
/// username from it, and signs in.
#[gpui::test]
fn recovery_uses_the_forms_server(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies.borrow_mut().extend([
        Err(FailureKind::InvalidCredentials.into()),
        Err(FailureKind::RecoveredSignInRequired.into()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_recover(w, cx)));
    assert!(!dialog_open(&view, &mut vcx));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(Key::HostRequired)
    );
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_recover(w, cx)));
    vcx.run_until_parked();
    // The username is filled in: the secret has the focus.
    vcx.simulate_input("kit-secret");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("short");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let dialog = vcx
        .read_entity(&view, |v, _| v.recover_dialog())
        .expect("open");
    assert_eq!(
        vcx.read_entity(&dialog, |d, _| d.error()),
        Some(Key::PasswordTooShort)
    );
    assert!(calls(&fake).is_empty());
    vcx.simulate_input("er than short");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake),
        ["recover h alice kit-secret shorter than short"]
    );
    assert!(
        dialog_open(&view, &mut vcx),
        "a wrong secret can be retyped"
    );
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(Key::RecoverFailed)
    );
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(!dialog_open(&view, &mut vcx));
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(Key::ErrorRecoveredSignInFailed)
    );
}

/// A busy server: the sign-in is sent again after the wait it asks for, and
/// Cancel (or Escape) stops the wait without another try.
#[gpui::test]
fn a_busy_server_is_tried_again_until_cancelled(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let busy = || Ok(BackendStep::Busy(Some(Duration::from_secs(20))));
    fake.replies
        .borrow_mut()
        .extend([busy(), busy(), Ok(connected())]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(stage(&view, &mut vcx), Stage::Busy);
    vcx.executor().advance_clock(Duration::from_secs(19));
    vcx.run_until_parked();
    assert_eq!(calls(&fake).len(), 1, "not before the asked wait");
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(calls(&fake).last().map(String::as_str), Some("retry"));
    assert_eq!(stage(&view, &mut vcx), Stage::Busy);

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("cancel")
    );
    vcx.executor().advance_clock(Duration::from_secs(60));
    vcx.run_until_parked();
    assert_eq!(calls(&fake).len(), 2, "nothing more was sent");
}

/// A sign-in under way can be given up: the form is back at once, and the
/// answer that comes later changes nothing on it.
#[gpui::test]
fn a_sign_in_under_way_is_cancelled(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(5),
        ..Fake::default()
    });
    (fake.replies.borrow_mut()).extend([Ok(BackendStep::NeedsTotp), Ok(connected())]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn);
    let cancel = vcx.debug_bounds("sign-in-cancel").expect("a way out");
    vcx.simulate_click(cancel.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("cancel")
    );
    assert!(vcx.debug_bounds("sign-in-cancel").is_none());

    // The next one starts before the first is answered.
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn);
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    assert_eq!(
        stage(&view, &mut vcx),
        Stage::SigningIn,
        "the answer to the cancelled one is dropped"
    );
    // Once the session starts it opens: Escape changes nothing any more.
    fake.connecting.set(true);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::SigningIn);
    fake.connecting.set(false);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
}

/// Edit Server starts with what is saved. A new name keeps the server; the
/// address of another server says what that means before it is saved.
#[gpui::test]
fn a_saved_server_is_edited(cx: &mut TestAppContext) {
    let at = |host: &str, name: &str, user: &str| SavedServer {
        key: format!("{host}:8443"),
        ..saved(host, name, user)
    };
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([at("home", "Home", "alice"), at("work", "Work", "")]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_server("home:8443", w, cx);
            v.open_edit_server("home:8443", w, cx);
        });
    });
    vcx.run_until_parked();
    let row = |vcx: &mut VisualTestContext, at: usize| {
        vcx.read_entity(&view, |v, _| {
            let s = &v.saved_servers()[at];
            (s.key.clone(), s.name.clone())
        })
    };
    // The name has the focus, with the caret after it.
    vcx.simulate_input("lab");
    assert!(vcx.debug_bounds("server-moves").is_none());
    vcx.simulate_keystrokes("tab");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("https://work:8443/i/abc");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-moves").is_some());
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("work:8443");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        row(&mut vcx, 0).1,
        "Home",
        "a server saved twice is refused"
    );

    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("lab:8443");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(row(&mut vcx, 0), ("lab:8443".into(), "Homelab".into()));
    assert_eq!(row(&mut vcx, 1).0, "work:8443");
    let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), user.as_ref()), ("lab:8443", "alice"));
}

/// The dash of a recovery code may be left out.
#[gpui::test]
fn a_recovery_code_without_its_dash_is_sent_with_it(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (_view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    vcx.simulate_input("abcde12345");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("totp abcde-12345")
    );
}

/// UI-46: a server the user asked to come back to signs in as soon as the
/// screen shows, once; a session that is over fills the form and says so.
#[gpui::test]
fn coming_back_to_a_server_signs_in_once(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let ended = SessionId::new(3).unwrap();
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .extend([saved("home", "Home", "alice"), saved("work", "Work", "bob")]);
    fake.replies
        .borrow_mut()
        .push_back(Err(FailureKind::SignInAgain.into()));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let to = ComeBack {
                server: "work".into(),
                user: owncord_client::types::UserId::new(7),
            };
            n.come_back_to(ended, to);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(calls(&fake).is_empty(), "its session has not ended yet");
    vcx.update(|_, cx| {
        let over = DeltaGroup::new(ended, Rev(1), vec![DeltaKind::SessionEnded]);
        models.update(cx, |m, cx| m.apply_group(over, cx));
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |_, cx| cx.notify());
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |_, cx| cx.notify());
    });
    vcx.run_until_parked();
    assert_eq!(calls(&fake), ["come_back work 7"]);
    assert_eq!(
        vcx.read_entity(&view, |v, _| v.flow().error()),
        Some(owncord_ui::Key::ErrorSignInAgain)
    );
    let (host, user) = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!((host.as_ref(), user.as_ref()), ("work:8443", "bob"));
    vcx.simulate_input("pw");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake).last().map(String::as_str),
        Some("sign_in work:8443 bob pw"),
        "the password field has the focus"
    );
}

fn go_to(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, to: OnConnect) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.go_to_connect(to);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

fn invite(link: &str) -> OnConnect {
    OnConnect::Invite(owncord_client::platform::deep_link::invite_input(link).unwrap())
}

/// UI-47: what the + menu and an invite link ask for is done on the sign-in
/// screen: a saved server signs in, a server never used only fills the
/// form, an invite fills the register dialog and asks its server nothing by
/// itself, and an invite to a server with an account fills the form.
#[gpui::test]
fn the_screen_does_what_it_was_opened_for(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let used = |mut s: SavedServer| {
        s.accounts = vec![owncord_client::types::UserId::new(7).unwrap()];
        s
    };
    fake.servers.borrow_mut().extend([
        used(saved("home:8443", "Home", "alice")),
        saved("new:8443", "New", ""),
    ]);
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    let sign_in = |key: &str| {
        let server = key.into();
        OnConnect::SignIn(ComeBack { server, user: None })
    };
    fake.replies
        .borrow_mut()
        .push_back(Err(FailureKind::SignInAgain.into()));
    go_to(&models, &mut vcx, sign_in("home:8443"));
    assert_eq!(calls(&fake), ["come_back home:8443 0"]);

    go_to(&models, &mut vcx, sign_in("new:8443"));
    assert_eq!(calls(&fake).len(), 1, "nobody signed in there yet");
    let host = vcx.read_entity(&view, |v, cx| v.form_values(cx)).0;
    assert_eq!(host.as_ref(), "new:8443:8443");

    go_to(&models, &mut vcx, OnConnect::AddServer);
    vcx.simulate_input("Typed in the Add Server dialog");
    let host = vcx.read_entity(&view, |v, cx| v.form_values(cx)).0;
    assert_eq!(host.as_ref(), "new:8443:8443", "not in the form");
    // The next wish replaces the dialog of the last one.
    go_to(
        &models,
        &mut vcx,
        invite("owncord://invite/abc123?host=chat.example"),
    );
    assert!(dialog_open(&view, &mut vcx));
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(fake.questions.borrow().as_slice(), [""; 0]);
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("long enough");
    vcx.executor().advance_clock(Duration::from_secs(5));
    vcx.run_until_parked();
    assert_eq!(fake.questions.borrow().as_slice(), ["chat.example"]);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let sent = calls(&fake);
    assert_eq!(
        sent.last().map(String::as_str),
        Some("register chat.example alice long enough abc123")
    );

    go_to(
        &models,
        &mut vcx,
        invite("owncord://invite/abc123?host=home:8443"),
    );
    assert!(!dialog_open(&view, &mut vcx));
    assert_eq!(calls(&fake), sent, "the user signs in");
    let user = vcx.read_entity(&view, |v, cx| v.form_values(cx)).1;
    assert_eq!(user.as_ref(), "alice");
}

/// What an invite link names for its server's certificate is handed on
/// before anything asks that server, from a link that opened the screen and
/// from one pasted in the register dialog.
#[gpui::test]
fn an_invite_link_vouches_before_its_server_is_asked(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let mut known = saved("home:8443", "Home", "alice");
    known.accounts = vec![owncord_client::types::UserId::new(7).unwrap()];
    fake.servers.borrow_mut().push(known);
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    let with = |host: &str, byte: &str| {
        format!("owncord://invite/abc123?host={host}&fp={}", byte.repeat(32))
    };
    go_to(&models, &mut vcx, invite(&with("home:8443", "ab")));
    assert_eq!(fake.vouched.borrow().as_slice(), ["home:8443 ab:ab"]);

    go_to(&models, &mut vcx, invite("owncord://invite/abc123?host=x"));
    assert_eq!(fake.vouched.borrow().len(), 1, "this link names none");
    let dialog = vcx
        .read_entity(&view, |v, _| v.register_dialog())
        .expect("the invite opened it");
    let pasted = with("chat.example", "cd");
    let form = ["x", "alice", "long enough", &pasted];
    vcx.update(|w, cx| dialog.update(cx, |d, cx| d.fill(form, w, cx)));
    vcx.run_until_parked();
    let asked = |fake: &Fake| fake.questions.borrow().iter().any(|q| q == "chat.example");
    assert!(!asked(&fake));
    assert_eq!(
        fake.vouched.borrow().as_slice(),
        ["home:8443 ab:ab", "chat.example cd:cd"]
    );
}

/// A server has one session: registering or recovering at a server that is
/// signed in to shows it and sends nothing.
#[gpui::test]
fn a_dialog_for_an_open_server_shows_that_server(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Open));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, _| {
            s.signed_in("home:8443", "Home", session());
        });
    });
    go_to(
        &models,
        &mut vcx,
        invite("owncord://invite/abc123?host=home:8443"),
    );
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("long enough");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(calls(&fake), [""; 0]);
    assert!(!dialog_open(&view, &mut vcx));
    let main = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).main());
    assert_eq!(
        main,
        owncord_viewmodel::Route::Server { session: session() }
    );
}

/// Another username for a server that is open says who is signed in there:
/// it does not show that account as if the sign-in had worked. The same
/// username shows its tab, whatever name the user bar has.
#[gpui::test]
fn another_account_for_an_open_server_is_refused(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let key = owncord_client::platform::server_key_of("https://h/a/link").unwrap();
    let key = key.as_str();
    fake.servers.borrow_mut().push(SavedServer {
        address: "h".into(),
        ..saved(key, "Home", "alice")
    });
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, _| {
            s.signed_in(key, "Home", session());
            s.set_user_name(session(), "Barn Owl");
        });
    });
    sign_in_by_keyboard(&mut vcx);
    assert_eq!(calls(&fake), [""; 0]);
    let words = vcx.read_entity(&view, |v, _| v.flow().error_lines());
    assert!(
        words
            .iter()
            .any(|w| w.contains("alice") && w.contains("Home")),
        "{words:?}"
    );
    let main =
        |vcx: &mut VisualTestContext| vcx.read_entity(&models, |m, cx| m.navigator.read(cx).main());
    assert_eq!(main(&mut vcx), owncord_viewmodel::Route::Connect);

    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_server(key, w, cx);
            v.submit(w, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(calls(&fake), [""; 0]);
    let session = session();
    assert_eq!(main(&mut vcx), owncord_viewmodel::Route::Server { session });
}

/// The screen is kept while a server is open: servers imported in Settings
/// meanwhile are listed when it shows again, and the answered card is gone.
#[gpui::test]
fn the_list_is_read_again_when_the_screen_comes_back(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        offer: RefCell::new(vec![offered("home.example", "Home")]),
        ..Fake::default()
    });
    fake.health
        .borrow_mut()
        .insert("home.example:8443".into(), ServerHealth::Unreachable);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(card(&view, &mut vcx), ImportCard::Offer);
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(session());
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.update(|_, cx| Shared(Rc::clone(&fake)).import_now(cx));
    // A server added in the current client since the start.
    fake.offer.borrow_mut().push(offered("new.example", "New"));
    navigator.update(&mut vcx, |n, cx| {
        n.show_connect();
        cx.notify();
    });
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&view, |v, _| v.saved_servers().len()), 1);
    assert_eq!(card(&view, &mut vcx), ImportCard::Hidden);
    assert!(vcx.read_entity(&view, |v, _| v.health_line("home.example").is_some()));
    let offer = vcx.read_entity(&view, |v, _| v.import_offer().len());
    assert_eq!(offer, 2, "the offer lists what an import would take now");
}

/// What a sign-in left to say names its server and stays until it is closed.
#[gpui::test]
fn a_sign_in_note_stays_until_it_is_closed(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let BackendStep::Connected(mut info) = connected() else {
        panic!()
    };
    info.notes = vec![
        SignInNote::RecoveryCodesLeft(2),
        SignInNote::PasswordNotSaved,
    ];
    let reply = Ok(BackendStep::Connected(info));
    fake.replies.borrow_mut().push_back(reply);
    let (_view, _, mut vcx) = open(cx, fake);
    sign_in_by_keyboard(&mut vcx);
    vcx.executor().advance_clock(Duration::from_secs(60));
    vcx.run_until_parked();
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    let said: Vec<_> = said.iter().map(|t| t.message.clone()).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said.iter().all(|t| t.contains("chat.example")), "{said:?}");
}

/// UI-02: typing replaces a refused code, so the next one is sent.
#[gpui::test]
fn the_next_code_replaces_a_refused_one(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.replies.borrow_mut().extend([
        Ok(BackendStep::NeedsTotp),
        Err(FailureKind::InvalidCredentials.into()),
        Ok(connected()),
    ]);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    for code in ["111111", "222222"] {
        assert_eq!(stage(&view, &mut vcx), Stage::Totp);
        vcx.simulate_input(code);
        vcx.executor().advance_clock(Duration::from_millis(500));
        vcx.run_until_parked();
    }
    assert_eq!(
        fake.calls.borrow().last().map(String::as_str),
        Some("totp 222222")
    );
}

/// Edge case: a code is asked for after the user went to another server. The
/// keyboard stays there, and the code is asked for on the way back.
#[gpui::test]
fn a_late_question_waits_for_the_sign_in_screen(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(SessionId::new(9).unwrap());
        cx.notify();
    });
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
    vcx.simulate_input("111111");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert_eq!(totp_calls(&fake), 0, "the keyboard was left alone");

    navigator.update(&mut vcx, |n, cx| {
        n.show_connect();
        cx.notify();
    });
    vcx.run_until_parked();
    vcx.simulate_input("222222");
    vcx.executor().advance_clock(Duration::from_millis(500));
    vcx.run_until_parked();
    assert_eq!(totp_calls(&fake), 1);
}

/// A sign-in that finishes after the user went back to another server leaves
/// that server on screen.
#[gpui::test]
fn a_late_sign_in_leaves_the_shown_server_alone(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (_view, models, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    let other = SessionId::new(9).unwrap();
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(other);
        cx.notify();
    });
    vcx.executor().advance_clock(Duration::from_secs(2));
    vcx.run_until_parked();
    let shown = vcx.read_entity(&navigator, |n, _| n.session());
    assert_eq!(shown, Some(other));
}

/// Edge case: the window closes to the tray while a sign-in is under way. It
/// goes on, and the session gets its tab.
#[gpui::test]
fn a_sign_in_outlives_its_window(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("chat.example:8443");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("hunter2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let signed_in = |cx: &mut TestAppContext| {
        cx.read_entity(&models, |m, cx| {
            m.servers.read(cx).active().and_then(|e| e.session)
        })
    };
    assert_eq!(signed_in(cx), None, "the answer is still on its way");
    vcx.update(|window, _| window.remove_window());
    drop(view);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(signed_in(cx), Some(session()));
}

/// An answer that waits for the user when nobody can give it is dropped.
#[gpui::test]
fn a_code_asked_after_the_window_closed_is_let_go(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(1),
        ..Fake::default()
    });
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (view, _models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("chat.example:8443");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("hunter2");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    vcx.update(|window, _| window.remove_window());
    drop(view);
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    // Once by the closing screen, once by the answer that came after it.
    assert_eq!(fake.let_go.get(), 2);
}

/// A sign-in to `key` that worked, as session `id`.
fn signed_in_to(key: &str, id: u64) -> Option<Result<BackendStep, StepFailure>> {
    let BackendStep::Connected(mut info) = connected() else {
        panic!();
    };
    info.session = SessionId::new(id).unwrap();
    info.server = key.to_owned().into();
    Some(Ok(BackendStep::Connected(info)))
}

fn launching(
    servers: &[&str],
    replies: impl IntoIterator<Item = (&'static str, u64, Option<Result<BackendStep, StepFailure>>)>,
) -> Rc<Fake> {
    let fake = Fake::default();
    let list = servers.iter().map(|k| remembered(k, k, "alice", true));
    fake.servers.borrow_mut().extend(list);
    for (key, secs, reply) in replies {
        let mut launches = fake.launches.borrow_mut();
        let line = launches.entry(key).or_default();
        line.push_back((Duration::from_secs(secs), reply));
    }
    Rc::new(fake)
}

fn main_session(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Option<u64> {
    let shown = |m: &ViewModels, cx: &App| m.navigator.read(cx).session().map(SessionId::get);
    vcx.read_entity(models, shown)
}

fn tabs(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(models, |m, cx| {
        let entries = m.servers.read(cx).entries();
        entries.iter().map(|e| e.key.to_string()).collect()
    })
}

fn wait(vcx: &mut VisualTestContext, secs: u64) {
    vcx.executor().advance_clock(Duration::from_secs(secs));
    vcx.run_until_parked();
}

/// Every server with Auto connect signs in at launch (UI-151). The first in
/// line is shown, also when another was faster; the others wait in their
/// tabs, one that gives no answer too.
#[gpui::test]
fn a_launch_signs_in_to_every_server(cx: &mut TestAppContext) {
    let waiting = match signed_in_to("work", 2) {
        Some(Ok(BackendStep::Connected(info))) => BackendStep::Connected(SignedInfo {
            waiting: true,
            ..info
        }),
        _ => panic!(),
    };
    let fake = launching(
        &["home", "work"],
        [
            ("home", 2, signed_in_to("home", 1)),
            ("work", 1, Some(Ok(waiting))),
        ],
    );
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(calls(&fake), ["launch home", "launch work"]);
    wait(&mut vcx, 1);
    assert_eq!(tabs(&models, &mut vcx), ["work"]);
    assert_eq!(main_session(&models, &mut vcx), None, "home comes first");
    wait(&mut vcx, 1);
    assert_eq!(tabs(&models, &mut vcx), ["home", "work"]);
    assert_eq!(main_session(&models, &mut vcx), Some(1));
    vcx.read_entity(&models, |m, cx| {
        let entries = m.servers.read(cx).entries();
        assert_eq!(entries[0].lost, None);
        assert!(entries[1].lost.is_some(), "work is waited for");
    });
    drop(view);
}

/// A server that cannot be asked, with no session kept, is tried again later
/// and shown once it is there.
#[gpui::test]
fn an_unreachable_server_is_tried_again(cx: &mut TestAppContext) {
    let away = Some(Err(FailureKind::Unreachable(Unreached::Down).into()));
    let replies = [("home", 0, away), ("home", 0, signed_in_to("home", 1))];
    let fake = launching(&["home"], replies);
    let (_view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(calls(&fake), ["launch home"]);
    assert_eq!(main_session(&models, &mut vcx), None);
    wait(&mut vcx, 8);
    assert_eq!(calls(&fake).len(), 2);
    assert_eq!(main_session(&models, &mut vcx), Some(1));
    wait(&mut vcx, 600);
    assert_eq!(calls(&fake).len(), 2, "done");
}

/// D-361: an app started in the tray has no window. It signs in all the
/// same, and a code waits for the sign-in screen.
#[gpui::test]
fn a_launch_needs_no_window(cx: &mut TestAppContext) {
    let fake = launching(
        &["home", "work"],
        [
            ("home", 0, Some(Ok(BackendStep::NeedsTotp))),
            ("work", 1, None),
        ],
    );
    let models = launch(cx, Rc::clone(&fake)).0;
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|cx| {
        let navigator = models.read(cx).navigator.clone();
        let to = navigator.update(cx, |n, _| n.take_on_connect());
        let (server, user) = ("home".into(), UserId::new(7));
        assert_eq!(to, Some(OnConnect::SignIn(ComeBack { server, user })));
    });
}

/// What the user types on the sign-in screen is not taken away: the server
/// waits in its tab.
#[gpui::test]
fn a_launch_leaves_a_sign_in_screen_in_use_alone(cx: &mut TestAppContext) {
    let fake = launching(&["home"], [("home", 2, signed_in_to("home", 1))]);
    let (_view, models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("chat");
    wait(&mut vcx, 2);
    assert_eq!(tabs(&models, &mut vcx), ["home"]);
    assert_eq!(main_session(&models, &mut vcx), None);
}

/// A code is a question for the sign-in screen when no other server shows.
#[gpui::test]
fn a_launch_that_needs_the_user_goes_on_in_the_form(cx: &mut TestAppContext) {
    let fake = launching(&["home"], [("home", 0, Some(Ok(BackendStep::NeedsTotp)))]);
    fake.replies
        .borrow_mut()
        .push_back(Ok(BackendStep::NeedsTotp));
    let (view, _models, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    assert_eq!(calls(&fake), ["launch home", "come_back home 7"]);
    assert_eq!(stage(&view, &mut vcx), Stage::Totp);
}

/// One click on a server with a remembered login signs in to it; one without
/// only fills the form.
#[gpui::test]
fn a_click_on_a_remembered_server_signs_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers.borrow_mut().extend([
        remembered("home", "Home", "alice", false),
        saved("work", "Work", "bob"),
    ]);
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let click = |row: &'static str, vcx: &mut VisualTestContext| {
        let at = vcx.debug_bounds(row).expect(row).center();
        vcx.simulate_click(at, gpui::Modifiers::default());
        vcx.run_until_parked();
    };
    click("server-work", &mut vcx);
    assert!(calls(&fake).is_empty());
    let host = vcx.read_entity(&view, |v, cx| v.form_values(cx)).0;
    assert_eq!(host.as_ref(), "work:8443");
    click("server-home", &mut vcx);
    assert_eq!(calls(&fake), ["come_back home 7"]);
}

/// The gear opens the app's settings before any sign-in.
#[gpui::test]
fn the_gear_opens_the_settings(cx: &mut TestAppContext) {
    let (_, models, mut vcx) = open(cx, Rc::new(Fake::default()));
    let gear = vcx.debug_bounds("connect-settings").expect("the gear");
    vcx.simulate_click(gear.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let open = vcx.read_entity(&models, |m, cx| m.navigator.read(cx).settings());
    assert!(open.is_some());
}

/// The boxes on the form count for an account registered on its server, and
/// not for one on another server.
#[gpui::test]
fn a_registration_takes_the_boxes_of_its_own_server(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Open));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.simulate_input("home:8443");
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_remember(true, cx)));
    for host in ["home:8443", "work:8443"] {
        register(&view, &mut vcx, [host, "alice", "long enough", ""]);
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
    }
    let sent: Vec<_> = (calls(&fake).into_iter())
        .filter(|c| c.starts_with("register"))
        .collect();
    assert_eq!(
        sent,
        [
            "register (kept) home:8443 alice long enough -",
            "register work:8443 alice long enough -"
        ]
    );
}

fn untrusted(address: &str) -> Rc<Fake> {
    let fake = Fake::default();
    let prompt = CertPrompt {
        host: address.to_owned().into(),
        fingerprint: "AA:BB".into(),
        previous: None,
    };
    let mut certificates = fake.certificates.borrow_mut();
    certificates.insert(address.into(), prompt);
    drop(certificates);
    Rc::new(fake)
}

/// The certificate of a typed address is asked about on the way to the
/// password, once; trusting it goes on in the form (D-484).
#[gpui::test]
fn a_certificate_is_asked_about_before_the_password(cx: &mut TestAppContext) {
    let fake = untrusted("h");
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|window, _| window.activate_window());
    vcx.simulate_input("h");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
    vcx.update(|w, cx| view.update(cx, |v, cx| v.trust_certificate(w, cx)));
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(*fake.calls.borrow(), ["trust offered AA:BB"]);
    vcx.simulate_input("u");
    let values = vcx.read_entity(&view, |v, cx| v.form_values(cx));
    assert_eq!(values, ("h".into(), "u".into()), "the next field has it");

    // The address did not change: no second question.
    vcx.simulate_keystrokes("shift-tab tab");
    vcx.run_until_parked();
    assert_eq!(*fake.certificates_asked.borrow(), ["h"]);
}

/// A sign-in that starts before the answer goes first: its own step asks.
#[gpui::test]
fn a_sign_in_is_not_interrupted_by_the_certificate_question(cx: &mut TestAppContext) {
    let fake = untrusted("h");
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.fill_form_for_test(["h", "u", "p"], w, cx);
            v.address_left(w, cx);
            v.submit(w, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(*fake.certificates_asked.borrow(), ["h"]);
    assert_eq!(*fake.calls.borrow(), ["sign_in h u p"]);
}

/// A refused certificate leaves the form as it is and says so; the server
/// is asked about again once it is picked again.
#[gpui::test]
fn a_picked_server_asks_about_its_certificate(cx: &mut TestAppContext) {
    let fake = untrusted("home:8443");
    fake.servers.borrow_mut().push(saved("home", "Home", "al"));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    let row = vcx.debug_bounds("server-home").expect("the row").center();
    for _ in 0..2 {
        vcx.simulate_click(row, gpui::Modifiers::none());
        vcx.run_until_parked();
        assert!(matches!(stage(&view, &mut vcx), Stage::Certificate(_)));
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert_eq!(stage(&view, &mut vcx), Stage::Form);
        let error = vcx.read_entity(&view, |v, _| v.flow().error());
        assert_eq!(error, Some(Key::CertNotAccepted));
    }
    assert!(!(fake.calls.borrow().iter()).any(|c| c.starts_with("trust")));
}

/// Typing the address of a saved server counts as picking it.
#[gpui::test]
fn a_typed_address_takes_the_choices_of_its_server(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let server = remembered("home", "Home", "al", true);
    fake.servers.borrow_mut().push(server);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    vcx.run_until_parked();
    vcx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.fill_form_for_test(["HOME", "", ""], w, cx);
            v.address_left(w, cx);
        });
    });
    let (choices, values) = vcx.read_entity(&view, |v, cx| (v.login_choices(), v.form_values(cx)));
    assert_eq!(choices, (true, true));
    assert_eq!(values.1.as_ref(), "al");
}

/// The user picked a server whose session the launch started just before:
/// its tab is shown as soon as it is there, without an error.
#[gpui::test]
fn a_server_the_launch_opened_first_is_shown(cx: &mut TestAppContext) {
    let fake = launching(&["home"], [("home", 2, signed_in_to("home", 1))]);
    let open_already = BackendStep::OpenAlready("home".into());
    fake.replies.borrow_mut().push_back(Ok(open_already));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    let row = vcx.debug_bounds("server-home").expect("the row").center();
    vcx.simulate_click(row, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(stage(&view, &mut vcx), Stage::Form);
    assert_eq!(vcx.read_entity(&view, |v, _| v.flow().error()), None);
    assert_eq!(main_session(&models, &mut vcx), None);
    wait(&mut vcx, 2);
    assert_eq!(main_session(&models, &mut vcx), Some(1));
}

/// While streaming the address of a saved server is under a bar and the field
/// shows dots; what goes to the server is the address itself.
#[gpui::test]
fn streamer_mode_covers_the_addresses(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.servers
        .borrow_mut()
        .push(saved("chat.example", "Friends", "alice"));
    let (_, _, mut vcx) = open(cx, Rc::clone(&fake));
    assert!(vcx.debug_bounds("streamer-cover").is_none());
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("streamer-cover").is_some());

    vcx.simulate_input("new.example");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("bob");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        fake.calls.borrow().first().map(String::as_str),
        Some("sign_in new.example bob p")
    );
}

/// A server that goes by its address is covered in the list, however the
/// address was typed; one with a name is not.
#[gpui::test]
fn streamer_mode_covers_a_server_named_by_its_address(cx: &mut TestAppContext) {
    for (name, covered) in [("", true), ("Friends", false)] {
        let fake = Rc::new(Fake::default());
        fake.servers.borrow_mut().push(SavedServer {
            address: "https://Chat.Example.org".into(),
            ..saved("chat.example.org", name, "alice")
        });
        let (_, _, mut vcx) = open(cx, fake);
        assert!(vcx.debug_bounds("server-name-cover").is_none());
        vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
        vcx.run_until_parked();
        let cover = vcx.debug_bounds("server-name-cover");
        assert_eq!(cover.is_some(), covered, "{name:?}");
        vcx.update(|_, cx| owncord_ui::streamer::set(false, cx));
    }
}

/// The fields for a recovery secret, a sign-in or recovery code and an
/// invite show dots while streaming, also when it starts with one open.
#[gpui::test]
fn streamer_mode_covers_what_lets_someone_in(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.registrations.set(takes(RegistrationMode::Invite));
    let (view, _, mut vcx) = open(cx, fake);
    vcx.simulate_input("chat.example");
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("alice");
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_recover(w, cx)));
    vcx.run_until_parked();
    let secret = vcx.read_entity(&view, |v, cx| {
        let dialog = v.recover_dialog().expect("open");
        dialog.read(cx).first_field(cx)
    });
    vcx.simulate_input("kit-secret");
    vcx.run_until_parked();
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| !secret.is_masked(cx));
    assert!(shown(&mut vcx));
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert!(!shown(&mut vcx));
    let typed = vcx.update(|_, cx| secret.value(cx));
    assert_eq!(typed.as_ref(), "kit-secret");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    vcx.update(|w, cx| view.update(cx, |v, cx| v.open_register(w, cx)));
    vcx.run_until_parked();
    let (code, invite) = vcx.read_entity(&view, |v, cx| {
        let dialog = v.register_dialog().expect("open");
        (v.code_field_for_test(), dialog.read(cx).invite_field())
    });
    assert!(vcx.update(|_, cx| code.is_masked(cx) && invite.is_masked(cx)));
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx.debug_bounds(name).expect(name).center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Without a keychain the question comes with the tick, and its answer is
/// remembered for the next server; a file that cannot be made says so.
#[gpui::test]
fn without_a_keychain_the_user_chooses_a_file(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.store.set(Some(SecretStore::Nowhere));
    fake.no_files.set(true);
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    assert!(vcx.debug_bounds("no-store").is_none(), "nothing to keep");

    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_remember(true, cx)));
    vcx.run_until_parked();
    click(&mut vcx, "no-store-forget");
    assert!(vcx.debug_bounds("no-store").is_none());
    let choices = vcx.read_entity(&view, |v, _| v.login_choices());
    assert_eq!(choices, (false, false));

    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_auto_login(true, cx)));
    vcx.run_until_parked();
    click(&mut vcx, "no-store-file");
    assert!(vcx.debug_bounds("no-store").is_some(), "it did not work");
    fake.no_files.set(false);
    click(&mut vcx, "no-store-file");
    assert!(vcx.debug_bounds("no-store").is_none());
    assert!(vcx.debug_bounds("store-in-file").is_some());
    assert_eq!(fake.calls.borrow().as_slice(), ["keep in files"; 2]);
}

/// Edge case: a keyring that is unlocked after the question came: ticking
/// the box again finds it.
#[gpui::test]
fn a_keychain_that_opens_later_ends_the_question(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    fake.store.set(Some(SecretStore::Nowhere));
    let (view, _, mut vcx) = open(cx, Rc::clone(&fake));
    let tick = |vcx: &mut VisualTestContext, on| {
        vcx.update(|_, cx| view.update(cx, |v, cx| v.set_remember(on, cx)));
        vcx.run_until_parked();
    };
    tick(&mut vcx, true);
    assert!(vcx.debug_bounds("no-store").is_some());
    fake.store.set(Some(SecretStore::Keychain));
    tick(&mut vcx, false);
    tick(&mut vcx, true);
    assert!(vcx.debug_bounds("no-store").is_none());
    assert!(vcx.debug_bounds("store-in-file").is_none());
}
