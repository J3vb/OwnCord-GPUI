//! Sign-in through the client, over faked sign-in steps: the shared setup
//! here, the tests by subject beside it.

mod launch;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use feat_connect::BackendStep;
use gpui::{AppContext as _, TestAppContext};
use owncord_bridge::{RuntimeSlot, Tokio};
use owncord_client::test_support::{DeviceCodeClaimed, FakeSignIn};
use owncord_client::types::{ServerRetention, SessionId, Unreached};
use owncord_client::{Client, ClientTimings};
use owncord_testserver::pending_cert;
use owncord_voice::UnavailableEngine;

use owncord_client::flow::{KeepChoice, Removed, StepFuture};
use owncord_client::types::ServerInfo;
use owncord_client::{
    ClientError, ClientHandle, Connected, FlowError, Parts, RegisterStep, Retry, SavedPassword,
    ServerHealth, SignInFlow, SignInStep, SignedIn, Target, TotpChallenge,
};

use super::*;

mod certificates;
mod fake_steps;
mod imported;
mod passwords;
mod servers;
mod sessions;
mod sign_in;

use fake_steps::*;

mod auto_connect;
mod web_page;

type StepResult = Result<BackendStep, StepFailure>;

type Release = tokio::sync::oneshot::Receiver<()>;

struct Setup {
    backend: ClientConnect,
    steps: Arc<FakeSteps>,
    _client: Client,
}

fn setup(cx: &mut TestAppContext, steps: Arc<FakeSteps>) -> Setup {
    setup_with(cx, steps, owncord_client::test_support::saved_profiles())
}

fn setup_with(cx: &mut TestAppContext, steps: Arc<FakeSteps>, profiles: ProfileStore) -> Setup {
    // Real runtime threads wake test tasks: allowed once parking is.
    cx.executor().allow_parking();
    let slot = RuntimeSlot::build().unwrap();
    let client = {
        let rt = slot.handle().unwrap();
        let _enter = rt.enter();
        let (engine, outputs) = UnavailableEngine::start();
        Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
    };
    cx.update(|cx| Tokio::init(cx, slot));
    let profiles = Arc::new(profiles);
    let backend = ClientConnect::with_steps(client.handle(), steps.clone() as _, profiles);
    Setup {
        backend,
        steps,
        _client: client,
    }
}

/// Runs a step to its result (the steps run on a real runtime).
fn run(cx: &mut TestAppContext, step: impl FnOnce(&mut App) -> StepTask) -> StepResult {
    let out = Rc::new(RefCell::new(None));
    let o = Rc::clone(&out);
    cx.update(|cx| {
        let task = step(cx);
        cx.spawn(async move |_| *o.borrow_mut() = Some(task.await))
            .detach();
    });
    let end = Instant::now() + Duration::from_secs(10);
    let (_tx, rx) = sync_channel::<()>(1);
    loop {
        cx.run_until_parked();
        if let Some(r) = out.borrow_mut().take() {
            return r;
        }
        assert!(Instant::now() < end, "the step did not finish");
        let _ = rx.recv_timeout(Duration::from_millis(5));
    }
}

/// Runs the app until `done`, within 10 seconds.
fn wait_for(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    let (_tx, rx) = sync_channel::<()>(1);
    loop {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        assert!(Instant::now() < end, "it did not happen");
        let _ = rx.recv_timeout(Duration::from_millis(5));
    }
}

fn request() -> SignInRequest {
    SignInRequest {
        address: "chat.example".to_owned(),
        username: "me".to_owned(),
        password: SecretString::from("password"),
        use_saved: false,
        remember: false,
        auto_login: false,
    }
}

fn remembering(auto_login: bool) -> SignInRequest {
    SignInRequest {
        remember: true,
        auto_login,
        ..request()
    }
}

fn saved_request() -> SignInRequest {
    SignInRequest {
        password: SecretString::from(""),
        use_saved: true,
        remember: true,
        ..request()
    }
}

fn nothing_pending(b: &ClientConnect) -> bool {
    b.sign_ins.newest_attempt().nothing_pending()
}

fn finish(
    cx: &mut TestAppContext,
    b: &ClientConnect,
    work: impl Future<Output = ()> + Send + 'static,
) {
    let step = async move {
        work.await;
        Err(FailureKind::Session.into())
    };
    let _ = run(cx, |cx| b.spawn(cx, step));
}

fn kept(s: &Setup) -> Vec<((String, i64), String)> {
    let mut v: Vec<_> = s.steps.kept.lock().unwrap().clone().into_iter().collect();
    v.sort();
    v
}
