//! The sign-in screen's state machine, free of views so every transition
//! is tested directly.

use std::time::Duration;

use gpui::SharedString;
use owncord_client::RefusalText;
use owncord_client::types::{FailureKind, Unreached};
use owncord_ui::{CertPrompt, Key, Text};

use crate::backend::{BackendStep, PhoneStep, Registrations, SignedInfo, StepFailure};

/// What the running step is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Job {
    /// Signing in from the form.
    #[default]
    SignIn,
    /// Creating an account from its dialog.
    Register,
    /// Recovering an account from its dialog.
    Recover,
    /// Asking about the certificate of the form's server before a password
    /// is typed.
    Check,
    /// Signing in by a phone that scans a code.
    Phone,
}

/// What the screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// The address, username and password form.
    Form,
    /// The password step runs.
    SigningIn,
    /// The code form.
    Totp,
    /// The code step runs.
    Verifying,
    /// The certificate prompt.
    Certificate(CertPrompt),
    /// The confirmed certificate is pinned and the step resumes.
    Trusting,
    /// `connect` waits for a sign-out of the same profile.
    SigningOut,
    /// The server is busy; the password step is sent again after a wait.
    Busy,
}

/// What the view does after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Nothing; show the new stage.
    Show,
    /// Call `retry_connect`.
    RetryConnect,
    /// Call `retry_connect` after this wait.
    RetryAfter(Duration),
    /// Stop waiting for a sign-out or a busy server: call `abandon`; the
    /// form shows.
    GaveUp,
    /// How the server takes registrations: check the register form again.
    Registrations(Registrations),
    /// The registration waits for an admin.
    PendingApproval,
    /// The account changed (or may have) but there is no session: close the
    /// dialog and sign in from the form, where the error shows.
    SignInInstead,
    /// The launch opened the saved server with this key: show it.
    Open(SharedString),
    /// Show this step of a phone's sign-in.
    Phone(PhoneStep),
    /// The session started.
    Connected(SignedInfo),
}

/// How many times in a row `connect` may wait for a sign-out of the same
/// profile (each wait is the client's barrier timeout, 5 s) before the
/// screen gives up and returns to the form.
pub const MAX_SIGN_OUT_WAITS: u8 = 6;

/// How long a sign-in keeps trying a busy server, the shortest wait
/// between tries, as the current client (`loginShared.ts`). The server
/// counts refused tries too, five a minute, so 15 s apart stays under it.
pub const BUSY_BUDGET: Duration = Duration::from_secs(70);
/// See [`BUSY_BUDGET`].
pub const BUSY_MIN_WAIT: Duration = Duration::from_secs(15);

/// The state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectFlow {
    stage: Stage,
    job: Job,
    error: Option<Key>,
    /// The server's words shown in place of the error's own text.
    server_words: Option<SharedString>,
    /// Where to appeal a ban.
    appeal: Option<SharedString>,
    sign_out_waits: u8,
    busy_waited: Duration,
}

impl Default for ConnectFlow {
    fn default() -> Self {
        Self {
            stage: Stage::Form,
            job: Job::SignIn,
            error: None,
            server_words: None,
            appeal: None,
            sign_out_waits: 0,
            busy_waited: Duration::ZERO,
        }
    }
}

/// The code as sent: six digits, or a recovery code with its dash, which may
/// be left out. Spaces do not count: many apps show "123 456". `None` when it
/// is neither.
pub fn normalized_code(code: &str) -> Option<String> {
    let code: String = code.split_whitespace().collect();
    if code.len() == 6 {
        return code.bytes().all(|b| b.is_ascii_digit()).then_some(code);
    }
    let (a, b) = match code.split_once('-') {
        Some(halves) => halves,
        None => code.split_at_checked(5)?,
    };
    let half = |s: &str| s.len() == 5 && s.bytes().all(|b| b.is_ascii_alphanumeric());
    (half(a) && half(b)).then(|| format!("{a}-{b}"))
}

/// The text of a failure the server words the same way every time, so ours
/// can stand in for it (`AUTH_SLICE_COPY` in J3vb/OwnCord
/// `Client/src/lib/apiShared.ts`).
fn known_words(words: &str) -> Option<Key> {
    Some(match words {
        "your account has been suspended" => Key::ErrorBanned,
        "account temporarily locked due to too many failed attempts" => Key::ErrorAccountLocked,
        "recovery temporarily locked due to too many failed attempts" => Key::ErrorRecoveryLocked,
        "invalid or expired two-factor challenge" => Key::ErrorTotpExpired,
        "too many failed attempts, try again later" => Key::ErrorTooManyAttempts,
        "registration queue is full, try again later" => Key::ErrorRegistrationQueueFull,
        "too many registrations from this address, try again later" => {
            Key::ErrorRegistrationRateLimited
        }
        _ => return None,
    })
}

/// Whether only the server's own words say what went wrong.
fn needs_words(kind: FailureKind, job: Job) -> bool {
    match kind {
        FailureKind::Refused
        | FailureKind::InvalidInput
        | FailureKind::RegistrationRejected
        | FailureKind::Server => true,
        FailureKind::InvalidCredentials => job == Job::Recover,
        _ => false,
    }
}

/// The first letter in upper case, as the server writes its sentences
/// without one.
fn sentence(words: &str) -> SharedString {
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>().into(),
        None => SharedString::default(),
    }
}

fn failure_text(kind: FailureKind, job: Job, in_totp: bool) -> Key {
    match (kind, job) {
        (FailureKind::Unconfirmed, Job::Recover) => return Key::ErrorRecoverUnconfirmed,
        (FailureKind::Unconfirmed, _) => return Key::ErrorRegisterUnconfirmed,
        (FailureKind::RecoveredSignInRequired, _) => return Key::ErrorRecoveredSignInFailed,
        (FailureKind::RegistrationPaused, _) => return Key::ErrorRegistrationPaused,
        (FailureKind::InvalidCredentials, Job::Recover) => return Key::RecoverFailed,
        (FailureKind::InvalidInput | FailureKind::RegistrationRejected, Job::Register) => {
            return Key::ErrorRegistrationFailed;
        }
        (FailureKind::InvalidInput, Job::Recover) => return Key::RecoverFailed,
        (FailureKind::InvalidCredentials | FailureKind::InvalidInput, Job::Phone) => {
            return Key::ErrorNotApproved;
        }
        _ => {}
    }
    match kind {
        FailureKind::Address => Key::HostInvalid,
        FailureKind::Certificate => Key::CertNotAccepted,
        FailureKind::InvalidCredentials if in_totp => Key::TotpFailed,
        FailureKind::InvalidCredentials => Key::ErrorInvalidCredentials,
        FailureKind::RateLimited => Key::ErrorRateLimited,
        FailureKind::Busy => Key::ErrorAuthBusy,
        FailureKind::Unreachable(why) => match why {
            Unreached::Offline => Key::ErrorOffline,
            Unreached::Down => Key::ErrorUnreachable,
            Unreached::Slow => Key::ErrorNoAnswer,
            Unreached::Filtered => Key::FilterBlocks,
        },
        FailureKind::Unavailable => Key::ErrorUnavailable,
        FailureKind::NotOwnCord => Key::ErrorNotOwnCord,
        FailureKind::Unreadable => Key::ErrorUnreadable,
        FailureKind::Session | FailureKind::SignOutPending => Key::ErrorSessionFailed,
        FailureKind::SavedPasswordGone => Key::ErrorSavedPasswordGone,
        FailureKind::SignInAgain => Key::ErrorSignInAgain,
        FailureKind::Keychain => Key::ErrorKeychain,
        FailureKind::NoPhoneSignIn => Key::ErrorNoPhoneSignIn,
        FailureKind::NotApproved => Key::ErrorNotApproved,
        FailureKind::OtherCertificate => Key::ScannedOtherCertificate,
        _ => Key::ErrorServer,
    }
}

impl ConnectFlow {
    /// The start: an empty form.
    pub fn new() -> Self {
        Self::default()
    }

    /// The stage.
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// The error shown, if any.
    pub fn error(&self) -> Option<Key> {
        self.error
    }

    /// Whether a step runs.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::SigningIn | Stage::Verifying | Stage::Trusting | Stage::SigningOut | Stage::Busy
        )
    }

    /// What the running (or last) step is for.
    pub fn job(&self) -> Job {
        self.job
    }

    /// The lines of the error: ours, or the server's words where only it can
    /// say what is wrong, then where to appeal a ban.
    pub fn error_lines(&self) -> Vec<SharedString> {
        let Some(key) = self.error else {
            return Vec::new();
        };
        let first = self
            .server_words
            .clone()
            .unwrap_or_else(|| Text::new(key).resolve());
        let appeal = self.appeal.clone().map(|contact| {
            Text::new(Key::ErrorBannedAppeal)
                .arg("contact", contact)
                .resolve()
        });
        std::iter::once(first).chain(appeal).collect()
    }

    fn set_error(&mut self, error: Option<Key>) {
        self.error = error;
        self.server_words = None;
        self.appeal = None;
    }

    /// Shows an error on the form without a step (a dialog that cannot open).
    pub fn show_error(&mut self, error: Key) {
        self.job = Job::SignIn;
        self.set_error(Some(error));
    }

    /// The same with a text of its own.
    pub fn show_words(&mut self, words: SharedString) {
        self.show_error(Key::ErrorServer);
        self.server_words = Some(words);
    }

    /// Clears the error (a dialog opens or closes).
    pub fn clear_error(&mut self) {
        self.set_error(None);
    }

    fn fail(&mut self, failure: StepFailure, in_totp: bool) {
        let StepFailure { kind, said } = failure;
        self.set_error(Some(failure_text(kind, self.job, in_totp)));
        let Some(RefusalText {
            message,
            appeal_contact,
            ..
        }) = said
        else {
            return;
        };
        if let Some(known) = message.as_deref().and_then(known_words) {
            self.error = Some(known);
            if known == Key::ErrorBanned {
                self.appeal = appeal_contact.map(Into::into);
            }
        } else if needs_words(kind, self.job) {
            self.server_words = message.as_deref().map(sentence);
        }
    }

    /// A dialog's form is complete and its step starts. Returns whether it
    /// may.
    pub fn start(&mut self, job: Job) -> bool {
        if self.stage != Stage::Form {
            return false;
        }
        self.set_error(None);
        self.job = job;
        self.stage = Stage::SigningIn;
        true
    }

    /// The wait for a busy server is over and the step is sent again.
    pub fn retrying(&mut self) {
        if self.stage == Stage::Busy {
            self.stage = Stage::SigningIn;
        }
    }

    /// Whether the step was sent again to a busy server, or waits to be.
    pub fn is_retrying(&self) -> bool {
        self.is_busy() && !self.busy_waited.is_zero()
    }

    /// The form was submitted. Returns whether to start the password step;
    /// an incomplete form shows its error instead.
    pub fn submit(&mut self, host: &str, username: &str, password: &str) -> bool {
        if self.stage != Stage::Form {
            return false;
        }
        let missing = if host.trim().is_empty() {
            Some(Key::HostRequired)
        } else if username.trim().is_empty() {
            Some(Key::UsernameRequired)
        } else if password.is_empty() {
            Some(Key::PasswordRequired)
        } else {
            None
        };
        self.set_error(missing);
        missing.is_none() && self.start(Job::SignIn)
    }

    /// A code was submitted. Returns whether to start the code step.
    pub fn submit_totp(&mut self, code: &str) -> bool {
        if self.stage != Stage::Totp {
            return false;
        }
        if normalized_code(code).is_none() {
            self.set_error(Some(Key::TotpInvalidCode));
            return false;
        }
        self.set_error(None);
        self.stage = Stage::Verifying;
        true
    }

    /// The server of the form has a certificate that needs an answer.
    /// Returns whether the question may show now.
    pub fn ask(&mut self, prompt: CertPrompt) -> bool {
        if self.stage != Stage::Form {
            return false;
        }
        self.set_error(None);
        self.job = Job::Check;
        self.stage = Stage::Certificate(prompt);
        true
    }

    /// The user trusts the certificate. Returns the fingerprint of the
    /// certificate shown, to resume with; `None` when no prompt is shown.
    pub fn trust(&mut self) -> Option<SharedString> {
        let Stage::Certificate(prompt) = &self.stage else {
            return None;
        };
        let fingerprint = prompt.fingerprint.clone();
        self.stage = Stage::Trusting;
        Some(fingerprint)
    }

    /// Whether the user may give up on the step that runs: a sign-in, or
    /// the wait for a busy server. An account that is being made or
    /// recovered cannot be taken back.
    pub fn can_cancel(&self) -> bool {
        self.stage == Stage::Busy
            || (self.is_busy() && matches!(self.job, Job::SignIn | Job::Phone))
    }

    /// The user gave up on the running sign-in: back to the form. Returns
    /// whether there was one.
    pub fn cancel(&mut self) -> bool {
        if !self.can_cancel() {
            return false;
        }
        *self = Self::default();
        true
    }

    /// The user refused the certificate or left the code form: back to the
    /// form. Returns whether the stage changed.
    pub fn back_to_form(&mut self) -> bool {
        let refused = matches!(self.stage, Stage::Certificate(_));
        if !refused && self.stage != Stage::Totp {
            return false;
        }
        self.stage = Stage::Form;
        self.set_error(refused.then_some(Key::CertNotAccepted));
        true
    }

    fn give_up(&mut self, error: Key) -> Next {
        self.sign_out_waits = 0;
        self.busy_waited = Duration::ZERO;
        self.stage = Stage::Form;
        self.set_error(Some(error));
        Next::GaveUp
    }

    /// The server is busy: wait as long as it asks, at least
    /// [`BUSY_MIN_WAIT`], until [`BUSY_BUDGET`] is used up.
    fn busy(&mut self, asked: Option<Duration>) -> Next {
        let wait = asked.unwrap_or_default().max(BUSY_MIN_WAIT);
        let waited = self.busy_waited.saturating_add(wait);
        if waited > BUSY_BUDGET {
            return self.give_up(Key::ErrorAuthBusy);
        }
        self.busy_waited = waited;
        self.stage = Stage::Busy;
        self.set_error(None);
        Next::RetryAfter(wait)
    }

    /// A step finished. Returns [`Next::GaveUp`] when a sign-out of the
    /// profile still ran after [`MAX_SIGN_OUT_WAITS`] waits; the caller then
    /// abandons the pending sign-in.
    pub fn finish(&mut self, result: Result<BackendStep, StepFailure>) -> Next {
        let in_totp = self.stage == Stage::Verifying;
        if !matches!(
            result,
            Ok(BackendStep::SigningOut)
                | Err(StepFailure {
                    kind: FailureKind::SignOutPending,
                    ..
                })
        ) {
            self.sign_out_waits = 0;
        }
        if !matches!(result, Ok(BackendStep::Busy(_))) {
            self.busy_waited = Duration::ZERO;
        }
        match result {
            Ok(BackendStep::Connected(info)) => {
                *self = Self::default();
                Next::Connected(info)
            }
            Ok(BackendStep::OpenAlready(key)) => {
                *self = Self::default();
                Next::Open(key)
            }
            Ok(BackendStep::Phone(step)) => {
                self.stage = Stage::SigningIn;
                Next::Phone(step)
            }
            Ok(BackendStep::NeedsTotp) => {
                self.stage = Stage::Totp;
                self.set_error(None);
                Next::Show
            }
            Ok(BackendStep::Certificate(prompt)) => {
                self.stage = Stage::Certificate(prompt);
                self.set_error(None);
                Next::Show
            }
            Ok(BackendStep::Trusted) => {
                *self = Self::default();
                Next::Show
            }
            Ok(BackendStep::Busy(asked)) => self.busy(asked),
            Ok(BackendStep::Registrations(found)) => {
                self.stage = Stage::Form;
                Next::Registrations(found)
            }
            Ok(BackendStep::PendingApproval) => {
                self.stage = Stage::Form;
                Next::PendingApproval
            }
            Ok(BackendStep::SigningOut)
            | Err(StepFailure {
                kind: FailureKind::SignOutPending,
                ..
            }) => {
                self.sign_out_waits = self.sign_out_waits.saturating_add(1);
                if self.sign_out_waits >= MAX_SIGN_OUT_WAITS {
                    return self.give_up(self.no_session_text(FailureKind::Session));
                }
                self.stage = Stage::SigningOut;
                self.set_error(None);
                Next::RetryConnect
            }
            Ok(BackendStep::NotConnected(kind)) => {
                self.stage = Stage::Form;
                self.set_error(Some(self.no_session_text(kind)));
                if matches!(self.job, Job::SignIn | Job::Phone) {
                    Next::Show
                } else {
                    Next::SignInInstead
                }
            }
            Err(failure) => {
                let kind = failure.kind;
                self.stage = if in_totp { Stage::Totp } else { Stage::Form };
                self.fail(failure, in_totp);
                // The server dropped the sign-in the code belongs to: no code
                // can finish it any more.
                if self.error == Some(Key::ErrorTotpExpired) {
                    return self.give_up(Key::ErrorTotpExpired);
                }
                match kind {
                    FailureKind::Unconfirmed | FailureKind::RecoveredSignInRequired => {
                        Next::SignInInstead
                    }
                    _ => Next::Show,
                }
            }
        }
    }
}

impl ConnectFlow {
    /// The error when the account was accepted but no session started.
    fn no_session_text(&self, kind: FailureKind) -> Key {
        match self.job {
            Job::SignIn | Job::Check | Job::Phone => failure_text(kind, Job::SignIn, false),
            Job::Register => Key::ErrorRegisteredSignInFailed,
            Job::Recover => Key::ErrorRecoveredSignInFailed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::SessionId;

    fn info() -> SignedInfo {
        SignedInfo {
            waiting: false,
            notes: Vec::new(),
            session: SessionId::new(1).unwrap(),
            server: "chat.example:443".into(),
            user_name: None,
            user: None,
            last_channel: None,
            drafts: Vec::new(),
        }
    }

    #[test]
    fn an_incomplete_form_names_the_missing_field() {
        let mut f = ConnectFlow::new();
        assert!(!f.submit(" ", "u", "p"));
        assert_eq!(f.error(), Some(Key::HostRequired));
        assert!(!f.submit("h", "", "p"));
        assert_eq!(f.error(), Some(Key::UsernameRequired));
        assert!(!f.submit("h", "u", ""));
        assert_eq!(f.error(), Some(Key::PasswordRequired));
        assert!(f.submit("h", "u", "p"));
        assert!(f.is_busy());
        assert!(!f.submit("h", "u", "p"), "one step at a time");
    }

    /// A sign-in can be given up while it runs, a registration only while it
    /// waits for a busy server: its account may be there already.
    #[test]
    fn only_what_can_be_taken_back_is_cancelled() {
        let mut f = ConnectFlow::new();
        assert!(!f.cancel(), "nothing runs");
        f.submit("h", "u", "p");
        assert!(f.cancel());
        assert_eq!(f, ConnectFlow::new());

        assert!(f.start(Job::Register));
        assert!(!f.cancel());
        f.finish(Ok(BackendStep::Busy(None)));
        assert!(f.can_cancel());
        f.retrying();
        assert!(!f.can_cancel());
    }

    #[test]
    fn totp_then_signing_out_then_connected() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        assert_eq!(f.finish(Ok(BackendStep::NeedsTotp)), Next::Show);
        assert!(!f.submit_totp("12345"));
        assert_eq!(f.error(), Some(Key::TotpInvalidCode));
        assert!(f.submit_totp("ABCDE-12345"));
        // A refused code keeps the code form.
        f.finish(Err(FailureKind::InvalidCredentials.into()));
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Totp, Some(Key::TotpFailed))
        );
        assert!(f.submit_totp("123456"));
        assert_eq!(f.finish(Ok(BackendStep::SigningOut)), Next::RetryConnect);
        assert_eq!(f.stage(), &Stage::SigningOut);
        assert!(f.is_busy());
        assert_eq!(
            f.finish(Ok(BackendStep::Connected(info()))),
            Next::Connected(info())
        );
        assert_eq!(f, ConnectFlow::new());
    }

    /// A session that does not start after an accepted code goes back to
    /// the form: the code was used and the backend kept nothing.
    #[test]
    fn a_session_failure_after_the_code_returns_to_the_form() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        f.finish(Ok(BackendStep::NeedsTotp));
        assert!(f.submit_totp("123456"));
        assert_eq!(
            f.finish(Ok(BackendStep::NotConnected(FailureKind::Unreachable(
                Unreached::Down
            )))),
            Next::Show
        );
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::ErrorUnreachable))
        );
        assert!(!f.submit_totp("123456"), "no code form to submit");
        assert!(f.submit("h", "u", "p"));
    }

    /// The "Signing out" wait gives up after a bounded number of tries.
    #[test]
    fn the_sign_out_wait_gives_up() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        for _ in 1..MAX_SIGN_OUT_WAITS {
            assert_eq!(f.finish(Ok(BackendStep::SigningOut)), Next::RetryConnect);
        }
        assert_eq!(f.finish(Ok(BackendStep::SigningOut)), Next::GaveUp);
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::ErrorSessionFailed))
        );
        assert!(!f.is_busy());
        // A new attempt gets the full number of waits again.
        f.submit("h", "u", "p");
        assert_eq!(f.finish(Ok(BackendStep::SigningOut)), Next::RetryConnect);
        assert_eq!(
            f.finish(Ok(BackendStep::Connected(info()))),
            Next::Connected(info())
        );
    }

    #[test]
    fn a_refused_certificate_returns_to_the_form() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        let prompt = CertPrompt {
            host: "h:443".into(),
            fingerprint: "AA:BB".into(),
            previous: None,
        };
        f.finish(Ok(BackendStep::Certificate(prompt)));
        assert!(!f.is_busy());
        assert!(f.back_to_form());
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::CertNotAccepted))
        );
        // Trusting resumes the step; a network failure then shows on the form.
        f.submit("h", "u", "p");
        f.finish(Ok(BackendStep::Certificate(CertPrompt {
            host: "h:443".into(),
            fingerprint: "AA".into(),
            previous: Some("BB".into()),
        })));
        assert_eq!(f.trust(), Some("AA".into()));
        f.finish(Err(FailureKind::Unreachable(Unreached::Down).into()));
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::ErrorUnreachable))
        );
    }

    fn said(kind: FailureKind, message: &str, appeal: Option<&str>) -> StepFailure {
        StepFailure {
            kind,
            said: Some(RefusalText {
                message: Some(message.to_owned()),
                appeal_contact: appeal.map(str::to_owned),
                retry_after: None,
            }),
        }
    }

    /// A code for a sign-in the server dropped starts over; a wrong code
    /// keeps the code form.
    #[test]
    fn an_expired_code_step_starts_over() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        f.finish(Ok(BackendStep::NeedsTotp));
        let mut refuse = |words| {
            assert!(f.submit_totp("123456"));
            let next = f.finish(Err(said(FailureKind::InvalidCredentials, words, None)));
            (next, f.stage().clone(), f.error())
        };
        assert_eq!(
            refuse("invalid two-factor code"),
            (Next::Show, Stage::Totp, Some(Key::TotpFailed))
        );
        assert_eq!(
            refuse("invalid or expired two-factor challenge"),
            (Next::GaveUp, Stage::Form, Some(Key::ErrorTotpExpired))
        );
    }

    /// A ban names where to appeal; a refusal this build does not know shows
    /// the server's words; a wrong password never does.
    #[test]
    fn a_refusal_says_what_is_wrong() {
        let lines = |failure: StepFailure| {
            let mut f = ConnectFlow::new();
            f.submit("h", "u", "p");
            f.finish(Err(failure));
            f.error_lines()
        };
        let banned = lines(said(
            FailureKind::Refused,
            "your account has been suspended",
            Some("owner@chat.example"),
        ));
        assert_eq!(banned.len(), 2);
        assert_eq!(banned[0], Text::new(Key::ErrorBanned).resolve());
        assert!(banned[1].contains("owner@chat.example"));
        assert_eq!(
            lines(said(FailureKind::Refused, "no entry today", None)),
            [SharedString::from("No entry today")]
        );
        assert_eq!(
            lines(said(FailureKind::InvalidCredentials, "wrong", None)),
            [Text::new(Key::ErrorInvalidCredentials).resolve()]
        );
        // A refusal of a kind this version does not know says why itself; a
        // server that is only busy or down is not asked to.
        assert_eq!(
            lines(said(FailureKind::Server, "come back on monday", None)),
            [SharedString::from("Come back on monday")]
        );
        assert_eq!(
            lines(said(FailureKind::Unavailable, "internal error", None)),
            [Text::new(Key::ErrorUnavailable).resolve()]
        );
        assert_eq!(
            lines(FailureKind::NotOwnCord.into()),
            [Text::new(Key::ErrorNotOwnCord).resolve()]
        );
    }

    /// The wait for a busy server has a floor and a budget, and a new
    /// attempt starts with a full one.
    #[test]
    fn a_busy_server_is_waited_for_within_a_budget() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        let mut tries = 0;
        while f.finish(Ok(BackendStep::Busy(None))) == Next::RetryAfter(BUSY_MIN_WAIT) {
            assert_eq!(f.stage(), &Stage::Busy);
            f.retrying();
            assert!(f.is_retrying());
            tries += 1;
        }
        assert_eq!(tries, 4);
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::ErrorAuthBusy))
        );
        assert!(!f.is_retrying());
        f.submit("h", "u", "p");
        let long = Some(BUSY_BUDGET + Duration::from_secs(1));
        assert_eq!(f.finish(Ok(BackendStep::Busy(long))), Next::GaveUp);
    }

    #[test]
    fn a_code_is_six_digits_or_two_halves() {
        assert_eq!(normalized_code(" 123456 ").as_deref(), Some("123456"));
        assert_eq!(normalized_code("123 456").as_deref(), Some("123456"));
        assert_eq!(
            normalized_code("abcde12345").as_deref(),
            Some("abcde-12345")
        );
        assert_eq!(
            normalized_code("abcde-12345").as_deref(),
            Some("abcde-12345")
        );
        for bad in [
            "",
            "12345",
            "12345a",
            "abcd-123456",
            "abcde--1234",
            "éééééé",
        ] {
            assert_eq!(normalized_code(bad), None, "{bad}");
        }
    }

    /// An account that was made or recovered without a session leads to the
    /// sign-in form, with its own text.
    #[test]
    fn an_account_without_a_session_signs_in_from_the_form() {
        for (job, text) in [
            (Job::Register, Key::ErrorRegisteredSignInFailed),
            (Job::Recover, Key::ErrorRecoveredSignInFailed),
        ] {
            let mut f = ConnectFlow::new();
            assert!(f.start(job));
            assert_eq!(
                f.finish(Ok(BackendStep::NotConnected(FailureKind::Session))),
                Next::SignInInstead
            );
            assert_eq!((f.stage(), f.error()), (&Stage::Form, Some(text)));
        }
    }
}
