//! `feat-connect` (L5): sign-in, the TOTP step, the certificate prompt and
//! the "Signing out" wait (section 3.5).
//!
//! Owns: the sign-in screen and its state machine. The client work sits
//! behind [`ConnectBackend`], which the app implements over
//! `owncord_client::SignInFlow`.
//!
//! Never: imports another feature; keeps a secret in view state.

pub mod backend;
pub mod flow;
mod launch;
pub mod qr_sign_in;
pub mod recover;
pub mod register;
pub mod servers;
pub mod view;

use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{RouteKind, ViewModels};

pub use backend::{
    BackendStep, ConnectBackend, ImportDone, ImportRowState, ImportServer, LaunchTask, NoteToast,
    PhoneNumber, PhoneStep, RecoverForm, RegisterForm, Registrations, SavedFileNotice, SignInNote,
    SignInRequest, SignedInfo, StepFailure, StepTask,
};
pub use flow::{ConnectFlow, Job, MAX_SIGN_OUT_WAITS, Next, Stage};
pub use owncord_ui::certificate::{self as cert, CertPrompt};
pub use owncord_ui::import_card;
pub use view::ConnectView;

/// Registers the sign-in screen as the `Connect` destination, and signs in
/// to the servers of the launch.
pub fn register(
    registry: &mut DestinationRegistry,
    models: Entity<ViewModels>,
    backend: Rc<dyn ConnectBackend>,
    cx: &mut App,
) {
    view::bind_keys(cx);
    launch::start(&backend, &models, cx);
    registry.register(RouteKind::Connect, move |window, cx| {
        let (backend, models) = (Rc::clone(&backend), models.clone());
        cx.new(|cx| ConnectView::new(backend, models, window, cx))
            .into()
    });
}

// Layer edge from docs/architecture.md section 2.4 not used yet.
use owncord_bridge as _;
