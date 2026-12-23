//! The launch sign-in of an app that started in the tray (D-361): Auto
//! connect without a sign-in screen. What needs the user is left to the
//! screen, which tries again when its window opens.

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Entity, Task};
use owncord_client::types::{FailureKind, SecretString, Unreached};
use owncord_viewmodel::ViewModels;

use crate::backend::{BackendStep, ConnectBackend, SignInRequest, StepFailure, StepTask};
use crate::view::apply_signed_in;

/// The waits between tries while the server cannot be reached; the last one
/// repeats. At login the network is often still coming up.
const RETRY: [Duration; 4] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// Signs in to the Auto connect server, trying again until it answers, the
/// user is needed, or a window is open (its screen signs in then).
pub fn sign_in_unseen(
    backend: Rc<dyn ConnectBackend>,
    models: Entity<ViewModels>,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        let mut waits = RETRY
            .iter()
            .chain(std::iter::repeat(&RETRY[RETRY.len() - 1]));
        loop {
            // `None` too once a screen took it.
            let Some(key) = backend.take_auto_connect() else {
                return;
            };
            let Some(step) = cx.update(|cx| start(&*backend, &key, cx)) else {
                backend.return_auto_connect();
                return;
            };
            let result = step.await;
            if let Ok(BackendStep::Connected(info)) = result {
                cx.update(|cx| apply_signed_in(info, &models, &backend.saved_servers(), cx));
                return;
            }
            // Whatever it waits for ends with this try.
            cx.update(backend.letting_go());
            backend.return_auto_connect();
            let Some(least) = try_again(&result) else {
                return;
            };
            let wait = waits.next().copied().unwrap_or(least).max(least);
            cx.background_executor().timer(wait).await;
            if cx.update(|cx| !cx.windows().is_empty()) {
                return;
            }
        }
    })
}

fn start(backend: &dyn ConnectBackend, key: &str, cx: &mut App) -> Option<StepTask> {
    let server = backend.saved_servers().into_iter().find(|s| s.key == key)?;
    let request = SignInRequest {
        address: server.address,
        username: server.username,
        password: SecretString::from(String::new()),
        use_saved: true,
        remember: true,
        auto_login: true,
    };
    Some(backend.sign_in(request, cx))
}

/// The least to wait before the same request makes sense again; `None` when
/// only the user can help.
fn try_again(result: &Result<BackendStep, StepFailure>) -> Option<Duration> {
    let kind = match result {
        Ok(BackendStep::Busy(wait)) => return Some(wait.unwrap_or_default()),
        Ok(BackendStep::SigningOut) => return Some(Duration::ZERO),
        Ok(BackendStep::NotConnected(kind)) => *kind,
        Ok(_) => return None,
        Err(failure) => failure.kind,
    };
    match kind {
        // A filter that blocks is not made better by asking often.
        FailureKind::Unreachable(Unreached::Filtered) | FailureKind::RateLimited => {
            Some(Duration::from_secs(60))
        }
        // The keychain opens with the user's desktop.
        FailureKind::Unreachable(_)
        | FailureKind::Server
        | FailureKind::Busy
        | FailureKind::SignOutPending
        | FailureKind::Session
        | FailureKind::Keychain => Some(Duration::ZERO),
        _ => None,
    }
}
