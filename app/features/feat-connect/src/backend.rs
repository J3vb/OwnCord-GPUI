//! The seam between the sign-in screen and the client: the app implements
//! [`ConnectBackend`] over `owncord_client::SignInFlow`, tests over fakes.
//! The backend keeps the secrets between steps (the TOTP challenge, the
//! pending certificate, the signed-in token); the view never holds them.

use gpui::{App, SharedString, Task};
use owncord_client::types::{FailureKind, SecretString, SessionId};

/// What the form submits.
#[derive(Debug)]
pub struct SignInRequest {
    /// Server address as typed.
    pub address: String,
    /// Username.
    pub username: String,
    /// Password.
    pub password: SecretString,
}

/// A certificate waiting for the user's decision (TLS-2, TLS-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertPrompt {
    /// The server (`host:port`).
    pub host: SharedString,
    /// The presented certificate's fingerprint.
    pub fingerprint: SharedString,
    /// The pinned fingerprint it replaces, for a changed certificate.
    pub previous: Option<SharedString>,
}

/// A session that started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedInfo {
    /// The session.
    pub session: SessionId,
    /// The server key, for the server tab.
    pub server: SharedString,
    /// The user's name, when the server sent it.
    pub user_name: Option<SharedString>,
}

/// Where a step led.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStep {
    /// The session started.
    Connected(SignedInfo),
    /// A TOTP or recovery code is needed.
    NeedsTotp,
    /// The certificate needs confirmation; the step resumes after
    /// [`ConnectBackend::trust_certificate`].
    Certificate(CertPrompt),
    /// A sign-out of the same profile still runs (`connect` returned
    /// `BarrierPending`); call [`ConnectBackend::retry_connect`].
    SigningOut,
    /// The password (and code) were accepted but the session did not
    /// start. Nothing stays pending: the sign-in starts over from the form.
    NotConnected(FailureKind),
}

/// The result of a step.
pub type StepTask = Task<Result<BackendStep, FailureKind>>;

/// Sign-in operations, each resolving on the UI thread.
pub trait ConnectBackend: 'static {
    /// The password step (then connect when no code is needed).
    fn sign_in(&self, request: SignInRequest, cx: &mut App) -> StepTask;
    /// The TOTP step (then connect).
    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask;
    /// Pins the pending certificate, when it is the one with `fingerprint`
    /// (the one the user saw), and resumes the step it stopped.
    fn trust_certificate(&self, fingerprint: SharedString, cx: &mut App) -> StepTask;
    /// Tries `connect` again after [`BackendStep::SigningOut`].
    fn retry_connect(&self, cx: &mut App) -> StepTask;
    /// Forgets every pending step (cancel, certificate refused).
    fn abandon(&self);
}
