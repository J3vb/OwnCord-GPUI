//! The seam between the sign-in screen and the client: the app implements
//! [`ConnectBackend`] over `owncord_client::SignInFlow`, tests over fakes.
//! The backend keeps the secrets between steps (the TOTP challenge, the
//! pending certificate, the signed-in token); the view never holds them.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, SharedString, Task};
pub use owncord_client::device_codes::scan::ScannedCode;
pub use owncord_client::device_codes::sign_in::{PhoneNumber, PhoneStep};
use owncord_client::flow::SecretStore;
pub use owncord_client::flow::{KeepChoice, SignInForm as SignInRequest};
pub use owncord_client::flow::{Registrations, SignInNote, StepFailure};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::server_list::ListedServer;
use owncord_client::types::{
    ChannelId, FailureKind, SavedDraft, SecretString, SessionId, UserId, VideoViews,
};
use owncord_client::{ProfileError, SavedServer, ServerHealth};
pub use owncord_ui::import_card::{ImportDone, ImportRowState, ImportServer};
use owncord_ui::{CertPrompt, Key, Text, Toast, ToastKind};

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
    /// The boxes on the sign-in form behind the dialog.
    pub keep: KeepChoice,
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
    /// The boxes on the sign-in form behind the dialog.
    pub keep: KeepChoice,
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
    /// The server gave no answer yet: the session waits for it.
    pub waiting: bool,
}

/// A [`SignInNote`] as the screen shows it.
pub trait NoteToast {
    /// The note about the server shown as `server`, until it is closed.
    fn toast(self, server: &str) -> Toast;
}

impl NoteToast for SignInNote {
    fn toast(self, server: &str) -> Toast {
        let text = match self {
            Self::RecoveryCodesLeft(0) => Text::new(Key::RecoveryCodesNone),
            Self::RecoveryCodesLeft(n) => {
                Text::new(Key::RecoveryCodesLeft).arg("count", n.to_string())
            }
            Self::PasswordNotSaved => Text::new(Key::PasswordNotSaved),
            Self::SessionNotKept => Text::new(Key::SessionNotKept),
            Self::NoKeychain => Text::new(Key::NoKeychain),
            Self::UnsentSetAside => Text::new(Key::UnsentSetAside),
            Self::UnsentNotRead => Text::new(Key::UnsentNotRead),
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
    /// The certificate of [`ConnectBackend::trust_offered`] is pinned.
    Trusted,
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
    /// The launch signed in to the saved server with this key just before:
    /// its tab comes.
    OpenAlready(SharedString),
    /// Something to show while a phone signs this PC in; go on with
    /// [`ConnectBackend::wait_for_phone`].
    Phone(PhoneStep),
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
    /// The settings could not be read: muted, no game shared and defaults
    /// for the rest this run, nothing saved.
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

    /// What the notice says.
    #[must_use]
    pub fn text(&self) -> Text {
        let (key, path) = match self {
            Self::PinsUnreadable(p) => (Key::SavedPinsUnreadable, p),
            Self::FolderUnusable(p) => (Key::SavedFolderUnusable, p),
            Self::ServersUnreadable(p) => (Key::SavedServersUnreadable, p),
            Self::VoicePinsUnreadable(p) => (Key::SavedVoicePinsUnreadable, p),
            Self::SettingsUnreadable(p) => (Key::SavedSettingsUnreadable, p),
            Self::Newer(p) => (Key::SavedFileNewer, p),
        };
        Text::new(key).arg("path", path.clone())
    }
}

/// The result of a step.
pub type StepTask = Task<Result<BackendStep, StepFailure>>;

/// The answer to a sign-in of the launch; `None` when the user took over.
pub type LaunchTask = Task<Option<Result<BackendStep, StepFailure>>>;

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
    /// Asks the server at `address` for a code a signed-in phone can scan;
    /// leads to [`PhoneStep::Code`].
    fn phone_code(&self, _address: &str, _cx: &mut App) -> StepTask {
        Task::ready(Err(FailureKind::NoPhoneSignIn.into()))
    }
    /// What the camera sees, on a device that scans codes.
    fn scanner(&self) -> Option<VideoViews> {
        None
    }
    /// Takes a code this device scanned; leads to [`PhoneStep::Confirm`].
    /// Go on with [`Self::wait_for_phone`].
    fn scanned_code(&self, _code: ScannedCode, _cx: &mut App) -> StepTask {
        Task::ready(Err(FailureKind::NoPhoneSignIn.into()))
    }
    /// Waits for what the phone does after the [`BackendStep::Phone`] just
    /// shown (then connect).
    fn wait_for_phone(&self, _cx: &mut App) -> StepTask {
        Task::ready(Err(FailureKind::NoPhoneSignIn.into()))
    }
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
    /// The certificate of the server at `address` when it needs the user's
    /// answer, before anything of the user is sent; `None` when it is
    /// trusted or no server answered. Apart from the steps.
    fn certificate(&self, _address: &str, _cx: &mut App) -> Task<Option<CertPrompt>> {
        Task::ready(None)
    }
    /// The user opened or pasted an invite link: the certificate it names for
    /// its server answers the question of a first connection there.
    fn vouch(&self, _invite: &InviteInput) {}
    /// Pins the certificate [`Self::certificate`] last asked about, when it
    /// is the one `shown`; leads to [`BackendStep::Trusted`].
    fn trust_offered(&self, _shown: &CertPrompt, _cx: &mut App) -> StepTask {
        Task::ready(Err(FailureKind::Certificate.into()))
    }
    /// Where a remembered sign-in is kept on this computer; `None` when that
    /// could not be asked.
    fn secret_store(&self, _cx: &mut App) -> Task<Option<SecretStore>> {
        Task::ready(None)
    }
    /// The user chose files, as there is no keychain (KEY-4); answers as
    /// [`Self::secret_store`].
    fn keep_in_files(&self, _cx: &mut App) -> Task<Option<SecretStore>> {
        Task::ready(None)
    }
    /// Tries again after [`BackendStep::SigningOut`] (`connect`) or
    /// [`BackendStep::Busy`] (the password step).
    fn retry_connect(&self, cx: &mut App) -> StepTask;
    /// Forgets every pending step (cancel, certificate refused). A step
    /// still running keeps its state.
    fn abandon(&self, cx: &mut App);
    /// Gives up on the sign-in under way: a step still running goes on
    /// unseen and leaves nothing behind. `false` when its session starts
    /// already; its answer comes as usual then.
    fn cancel(&self, cx: &mut App) -> bool;
    /// What to run once the screen of the newest attempt is gone: it drops
    /// what that attempt keeps for an answer.
    fn letting_go(&self) -> Box<dyn FnOnce(&mut App)> {
        Box::new(|_| {})
    }
    /// Closes `session`, which ended for good, as another sign-in to its
    /// server starts; the server and what is kept for it stay.
    fn close_ended(&self, _session: SessionId, _cx: &mut App) {}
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
    /// Changes a saved server's name and address (the Edit Server dialog);
    /// returns its key now. Another server's address takes nothing over but
    /// the username, and what was kept for the old one is removed.
    ///
    /// # Errors
    ///
    /// Why the list refused it.
    fn edit_server(
        &self,
        key: &str,
        name: &str,
        address: &str,
        cx: &mut App,
    ) -> Result<String, ProfileError>;
    /// Turns Auto connect on or off for a saved server; answers whether it
    /// is on now. It needs a kept sign-in, or one that runs now.
    fn set_auto_login(&self, key: &str, on: bool, cx: &mut App) -> Task<bool>;
    /// The saved servers to sign in to at launch, in list order.
    fn launch_servers(&self) -> Vec<String> {
        Vec::new()
    }
    /// Signs in to a server of [`Self::launch_servers`], apart from the
    /// steps of the sign-in screen; `None` when the user took over there.
    /// Nothing stays pending.
    fn launch(&self, _key: &str, _cx: &mut App) -> LaunchTask {
        Task::ready(None)
    }
    /// Signs in anew, asking nothing, to the server of `session`: the launch
    /// started it with the kept sign-in, and the server refused that. The new
    /// session comes in its place; with any other answer `session` stays.
    fn renew(&self, _session: SessionId, _cx: &mut App) -> LaunchTask {
        Task::ready(None)
    }
    /// Reads the current client's saved servers off the UI thread (UI-34),
    /// and nothing else of it; empty when it is not on this PC or has none.
    fn import_offer(&self, _cx: &mut App) -> Task<Vec<ImportServer>> {
        Task::ready(Vec::new())
    }
    /// Whether the import was answered before (imported, or Not now): the
    /// first-run card is then not shown by itself.
    fn import_answered(&self) -> bool {
        true
    }
    /// Imports the servers [`Self::import_offer`] last read, with their pins
    /// and the settings, which are read now.
    fn import_now(&self, _cx: &mut App) -> Task<Option<ImportDone>> {
        Task::ready(None)
    }
    /// Records Not now.
    fn decline_import(&self) {}
    /// The public server list, `None` while the user has it turned off.
    fn discovery(&self) -> Option<Rc<dyn Discovery>> {
        None
    }
}

/// The public server list of the Discover tab.
pub trait Discovery {
    /// The servers that can be joined, `None` when the list did not come.
    fn load(&self, cx: &mut App) -> Task<Option<Arc<[ListedServer]>>>;
    /// The user goes on with `server`, so [`Self::listed`] speaks of it.
    fn join(&self, server: &ListedServer);
    /// Whether `fingerprint` is the one the list gives for the server at
    /// `address`; `None` when it says nothing about that one.
    fn listed(&self, address: &str, fingerprint: &str) -> Option<bool>;
}
