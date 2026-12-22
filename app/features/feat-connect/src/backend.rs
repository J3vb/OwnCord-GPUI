//! The seam between the sign-in screen and the client: the app implements
//! [`ConnectBackend`] over `owncord_client::SignInFlow`, tests over fakes.
//! The backend keeps the secrets between steps (the TOTP challenge, the
//! pending certificate, the signed-in token); the view never holds them.

use gpui::{App, SharedString, Task};
use owncord_client::types::{ChannelId, FailureKind, SavedDraft, SecretString, SessionId, UserId};
use owncord_client::{ProfileError, SavedServer, ServerHealth};

/// What the form submits.
#[derive(Debug)]
pub struct SignInRequest {
    /// Server address as typed.
    pub address: String,
    /// Username.
    pub username: String,
    /// Password; empty with `use_saved`.
    pub password: SecretString,
    /// Sign in with the password the keychain remembers for this server's
    /// account instead of `password`.
    pub use_saved: bool,
    /// Remember the password once the session starts (Remember password).
    pub remember: bool,
    /// Sign in at launch from now on (Auto connect); needs `remember`.
    pub auto_login: bool,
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
    /// The user's id, when the server sent it.
    pub user: Option<UserId>,
    /// The channel the last session of this account showed (warm start),
    /// opened instead of the first channel.
    pub last_channel: Option<ChannelId>,
    /// The drafts the last session of this account left.
    pub drafts: Vec<(ChannelId, SavedDraft)>,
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

/// A saved file that did not load, shown on the sign-in screen
/// (TLS-12, section 11.2). Each holds the file's path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedFileNotice {
    /// The certificate pins could not be read: sign-in is off this run.
    PinsUnreadable(SharedString),
    /// The saved servers could not be read: the list starts empty and is
    /// not saved.
    ServersUnreadable(SharedString),
    /// The voice peer pins could not be read: voice calls are off this
    /// run (sign-in is not).
    VoicePinsUnreadable(SharedString),
    /// The settings could not be read: defaults this run, nothing saved.
    SettingsUnreadable(SharedString),
    /// A file from a newer version: read, but not saved this run.
    Newer(SharedString),
}

impl SavedFileNotice {
    /// Whether sign-in must not run.
    #[must_use]
    pub fn blocks_sign_in(&self) -> bool {
        matches!(self, Self::PinsUnreadable(_))
    }
}

/// A server the current client has saved, offered for import (UI-34).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportServer {
    /// Its server key.
    pub key: SharedString,
    /// The name it has there.
    pub name: SharedString,
    /// Its address.
    pub address: SharedString,
}

/// What an import did with one offered server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportRowState {
    /// Added to the saved servers.
    Imported,
    /// Already saved here; left as it is.
    AlreadyHere,
    /// Not added (the list is full, or its file is not saved this run).
    Skipped,
}

/// The result of an import, per offered server in offer order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDone {
    /// Each offered server and what happened to it.
    pub rows: Vec<(ImportServer, ImportRowState)>,
    /// Some trusted certificates or voice keys could not be read or kept.
    pub pins_missed: bool,
    /// How many settings came over from the current client.
    pub settings: usize,
}

impl ImportDone {
    /// How many rows are in `state`.
    #[must_use]
    pub fn count(&self, state: ImportRowState) -> usize {
        self.rows.iter().filter(|(_, s)| *s == state).count()
    }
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
    /// The saved servers, in list order (UI-01).
    fn saved_servers(&self) -> Vec<SavedServer>;
    /// Removes a saved server from the list and its accounts' keychain
    /// entries (KEY-6); nothing on the server changes.
    fn forget_server(&self, key: &str, cx: &mut App);
    /// The saved files that did not load this run.
    fn saved_file_notices(&self) -> Vec<SavedFileNotice>;
    /// Asks the server at `address` how it is (the row's health line).
    fn check_health(&self, address: &str, cx: &mut App) -> Task<ServerHealth>;
    /// Adds a server by hand (the Add Server dialog); returns its key.
    ///
    /// # Errors
    ///
    /// Why the list refused it.
    fn add_server(&self, name: &str, address: &str) -> Result<String, ProfileError>;
    /// Turns Auto connect on or off for a saved server; returns whether it
    /// is on now (it needs a remembered password).
    fn set_auto_login(&self, key: &str, on: bool) -> bool;
    /// The saved server to sign in to at launch: `Some` at most once per
    /// app run, so a later sign-in screen does not sign in by itself.
    fn take_auto_connect(&self) -> Option<String>;
    /// Reads the current client's saved servers off the UI thread (UI-34);
    /// empty when it is not on this PC or has none.
    fn import_offer(&self, _cx: &mut App) -> Task<Vec<ImportServer>> {
        Task::ready(Vec::new())
    }
    /// Whether the import was answered before (imported, or Not now): the
    /// first-run card is then not shown by itself.
    fn import_answered(&self) -> bool {
        true
    }
    /// Imports what [`Self::import_offer`] last read, with its pins.
    fn import_now(&self) -> Option<ImportDone> {
        None
    }
    /// Records Not now.
    fn decline_import(&self) {}
}
