//! The seam between the sign-in screen and the client: the app implements
//! [`ConnectBackend`] over `owncord_client::SignInFlow`, tests over fakes.
//! The backend keeps the secrets between steps (the TOTP challenge, the
//! pending certificate, the signed-in token); the view never holds them.

use std::time::Duration;

use gpui::{App, SharedString, Task};
use owncord_client::types::{
    ChannelId, FailureKind, RegistrationMode, SavedDraft, SecretString, SessionId, UserId,
};
use owncord_client::{ProfileError, RefusalText, SavedServer, ServerHealth};
pub use owncord_ui::import_card::{ImportDone, ImportRowState, ImportServer};
use owncord_ui::{CertPrompt, Key, Text, Toast, ToastKind};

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

/// What the register dialog submits.
#[derive(Debug)]
pub struct RegisterForm {
    /// Server address as typed.
    pub address: String,
    /// The username asked for.
    pub username: String,
    /// The password.
    pub password: SecretString,
    /// The invite code, where the server asks for one.
    pub invite: Option<SecretString>,
}

/// What the account recovery dialog submits.
#[derive(Debug)]
pub struct RecoverForm {
    /// Server address as typed.
    pub address: String,
    /// Username.
    pub username: String,
    /// The recovery kit secret, or a credential from the server owner.
    pub secret: SecretString,
    /// The password the account gets.
    pub new_password: SecretString,
}

/// How a server takes registrations, asked before the form is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Registrations {
    /// Who may register; unknown (an older server, a failed read) asks for
    /// an invite.
    pub mode: RegistrationMode,
    /// Days messages are kept, `0` for good; `None` when not known.
    pub retention_days: Option<u32>,
}

/// Why a step failed, with the server's words when it gave any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFailure {
    /// The class of failure.
    pub kind: FailureKind,
    /// What the server said.
    pub said: Option<RefusalText>,
}

impl From<FailureKind> for StepFailure {
    fn from(kind: FailureKind) -> Self {
        Self { kind, said: None }
    }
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
    /// What the user should know now that they are in.
    pub notes: Vec<SignInNote>,
    /// The drafts the last session of this account left.
    pub drafts: Vec<(ChannelId, SavedDraft)>,
}

/// What the user should know after a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignInNote {
    /// A recovery code was used; so many are left.
    RecoveryCodesLeft(u32),
    /// The password was to be remembered and could not be saved.
    PasswordNotSaved,
    /// The system keychain did not open.
    NoKeychain,
    /// A log out left something in the keychain or on disk.
    LogOutNotRemoved,
    /// The server did not get the log out.
    LogOutNotTold,
    /// A removed server left something behind on this PC.
    ServerNotCleared,
}

impl SignInNote {
    /// The note about the server shown as `server`, until it is closed.
    pub fn toast(self, server: &str) -> Toast {
        let text = match self {
            Self::RecoveryCodesLeft(0) => Text::new(Key::RecoveryCodesNone),
            Self::RecoveryCodesLeft(n) => {
                Text::new(Key::RecoveryCodesLeft).arg("count", n.to_string())
            }
            Self::PasswordNotSaved => Text::new(Key::PasswordNotSaved),
            Self::NoKeychain => Text::new(Key::NoKeychain),
            Self::LogOutNotRemoved => Text::new(Key::LogOutNotRemoved),
            Self::LogOutNotTold => Text::new(Key::LogOutNotTold),
            Self::ServerNotCleared => Text::new(Key::ServerNotCleared),
        };
        Toast::new(ToastKind::Warning, text.arg("server", server.to_owned())).sticky()
    }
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
    /// The server has no room for the password check now. The step stays
    /// pending; call [`ConnectBackend::retry_connect`] after a wait of at
    /// least this long.
    Busy(Option<Duration>),
    /// How the server takes registrations ([`ConnectBackend::look_up`]).
    Registrations(Registrations),
    /// The account exists and waits for an admin; there is no session.
    PendingApproval,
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
    /// A folder of saved files can't be used, so none was loaded: sign-in
    /// is off this run.
    FolderUnusable(SharedString),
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
        matches!(self, Self::PinsUnreadable(_) | Self::FolderUnusable(_))
    }
}

/// The result of a step.
pub type StepTask = Task<Result<BackendStep, StepFailure>>;

/// Sign-in operations, each resolving on the UI thread.
pub trait ConnectBackend: 'static {
    /// The password step (then connect when no code is needed).
    fn sign_in(&self, request: SignInRequest, cx: &mut App) -> StepTask;
    /// Back to the saved server `key` as `user` (`None`: the account signed
    /// in with last): with the kept sign-in while the server accepts it,
    /// otherwise with the saved password. What is remembered stays as it was.
    fn come_back(&self, key: &str, user: Option<UserId>, cx: &mut App) -> StepTask;
    /// The TOTP step (then connect).
    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask;
    /// Asks the server at `address` how it takes registrations, with a
    /// certificate prompt when it is not trusted yet.
    fn look_up(&self, address: &str, cx: &mut App) -> StepTask;
    /// The same without a prompt or an error, while the address is typed:
    /// `None` when the server is not trusted yet or did not answer.
    fn registrations(&self, address: &str, cx: &mut App) -> Task<Option<Registrations>>;
    /// Creates an account (then connects, unless an admin must approve).
    fn register(&self, form: RegisterForm, cx: &mut App) -> StepTask;
    /// Recovers an account (then connects).
    fn recover(&self, form: RecoverForm, cx: &mut App) -> StepTask;
    /// Pins the pending certificate, when it is the one with `fingerprint`
    /// (the one the user saw), and resumes the step it stopped.
    fn trust_certificate(&self, fingerprint: SharedString, cx: &mut App) -> StepTask;
    /// Tries again after [`BackendStep::SigningOut`] (`connect`) or
    /// [`BackendStep::Busy`] (the password step).
    fn retry_connect(&self, cx: &mut App) -> StepTask;
    /// Forgets every pending step (cancel, certificate refused). A step
    /// still running keeps its state.
    fn abandon(&self);
    /// What to run once the screen of the newest attempt is gone: it drops
    /// what that attempt keeps for an answer.
    fn letting_go(&self) -> Box<dyn FnOnce(&mut App)> {
        Box::new(|_| {})
    }
    /// The saved servers, in list order (UI-01).
    fn saved_servers(&self) -> Vec<SavedServer>;
    /// Removes a saved server from the list and its accounts' keychain
    /// entries (KEY-6); nothing on the server changes.
    fn forget_server(&self, key: &str, cx: &mut App);
    /// The saved files that did not load this run.
    fn saved_file_notices(&self) -> Vec<SavedFileNotice>;
    /// The last account that was signed in was deleted; until the next
    /// attempt to sign in.
    fn account_deleted(&self) -> bool {
        false
    }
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
    /// The launch sign-in did not get through before its screen closed: the
    /// next one may try.
    fn return_auto_connect(&self) {}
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
    fn import_now(&self, _cx: &mut App) -> Option<ImportDone> {
        None
    }
    /// Records Not now.
    fn decline_import(&self) {}
}
