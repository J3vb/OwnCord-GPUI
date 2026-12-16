//! Sign-in screen interaction: the keyboard path through the form, the code
//! step and the "Signing out" wait, and the certificate prompt.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, ConnectView, SignInRequest, SignedInfo, Stage,
    StepTask,
};
use gpui::{
    App, AppContext as _, Entity, SharedString, Task, TestAppContext, VisualTestContext, px, size,
};
use owncord_client::types::{ExposeSecret, FailureKind, SecretString, SessionId};
use owncord_viewmodel::{Route, TimeZone, ViewModels};

#[derive(Default)]
struct Fake {
    calls: RefCell<Vec<String>>,
    replies: RefCell<VecDeque<Result<BackendStep, FailureKind>>>,
    retry_delay: Duration,
}

impl Fake {
    fn next(&self) -> Result<BackendStep, FailureKind> {
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(FailureKind::Server))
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
    fn sign_in(&self, req: SignInRequest, _cx: &mut App) -> StepTask {
        self.0.calls.borrow_mut().push(format!(
            "sign_in {} {} {}",
            req.address,
            req.username,
            req.password.expose_secret()
        ));
        Task::ready(self.0.next())
    }
    fn verify_totp(&self, code: SecretString, _cx: &mut App) -> StepTask {
        self.0
            .calls
            .borrow_mut()
            .push(format!("totp {}", code.expose_secret()));
        Task::ready(self.0.next())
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
    fn abandon(&self) {
        self.0.calls.borrow_mut().push("abandon".into());
    }
}

fn session() -> SessionId {
    SessionId::new(7).unwrap()
}

fn connected() -> BackendStep {
    BackendStep::Connected(SignedInfo {
        session: session(),
        server: "chat.example:8443".into(),
        user_name: Some("alice".into()),
    })
}

fn open(
    cx: &mut TestAppContext,
    fake: Rc<Fake>,
) -> (Entity<ConnectView>, Entity<ViewModels>, VisualTestContext) {
    owncord_ui::testing::init(cx);
    cx.update(feat_connect::view::bind_keys);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let m = models.clone();
    let (view, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            let backend: Rc<dyn ConnectBackend> = Rc::new(Shared(fake));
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
