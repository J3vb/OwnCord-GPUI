//! The sign-in screen's state machine, free of views so every transition
//! is tested directly.

use gpui::SharedString;
use owncord_client::types::FailureKind;
use owncord_ui::Key;

use crate::backend::{BackendStep, CertPrompt, SignedInfo};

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
}

/// What the view does after a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Nothing; show the new stage.
    Show,
    /// Call `retry_connect`.
    RetryConnect,
    /// Stop waiting for a sign-out: call `abandon`; the form shows.
    GaveUp,
    /// The session started.
    Connected(SignedInfo),
}

/// How many times in a row `connect` may wait for a sign-out of the same
/// profile (each wait is the client's barrier timeout, 5 s) before the
/// screen gives up and returns to the form.
pub const MAX_SIGN_OUT_WAITS: u8 = 6;

/// The state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectFlow {
    stage: Stage,
    error: Option<Key>,
    sign_out_waits: u8,
}

impl Default for ConnectFlow {
    fn default() -> Self {
        Self {
            stage: Stage::Form,
            error: None,
            sign_out_waits: 0,
        }
    }
}

fn valid_code(code: &str) -> bool {
    let b = code.as_bytes();
    match b.len() {
        6 => b.iter().all(u8::is_ascii_digit),
        11 => b.iter().enumerate().all(|(i, c)| {
            if i == 5 {
                *c == b'-'
            } else {
                c.is_ascii_alphanumeric()
            }
        }),
        _ => false,
    }
}

fn failure_text(kind: FailureKind, in_totp: bool) -> Key {
    match kind {
        FailureKind::Address => Key::HostInvalid,
        FailureKind::Certificate => Key::CertNotAccepted,
        FailureKind::InvalidCredentials if in_totp => Key::TotpFailed,
        FailureKind::InvalidCredentials => Key::ErrorInvalidCredentials,
        FailureKind::RateLimited => Key::ErrorRateLimited,
        FailureKind::Unreachable => Key::ErrorUnreachable,
        FailureKind::Session | FailureKind::SignOutPending => Key::ErrorSessionFailed,
        FailureKind::SavedPasswordGone => Key::ErrorSavedPasswordGone,
        FailureKind::Keychain => Key::ErrorKeychain,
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
            Stage::SigningIn | Stage::Verifying | Stage::Trusting | Stage::SigningOut
        )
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
        self.error = missing;
        if missing.is_some() {
            return false;
        }
        self.stage = Stage::SigningIn;
        true
    }

    /// A code was submitted. Returns whether to start the code step.
    pub fn submit_totp(&mut self, code: &str) -> bool {
        if self.stage != Stage::Totp {
            return false;
        }
        if !valid_code(code.trim()) {
            self.error = Some(Key::TotpInvalidCode);
            return false;
        }
        self.error = None;
        self.stage = Stage::Verifying;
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

    /// The user refused the certificate, or left the code form: back to
    /// the form. Returns whether the stage changed.
    pub fn back_to_form(&mut self) -> bool {
        let refused = matches!(self.stage, Stage::Certificate(_));
        if !refused && self.stage != Stage::Totp {
            return false;
        }
        self.stage = Stage::Form;
        self.error = refused.then_some(Key::CertNotAccepted);
        true
    }

    /// A step finished. Returns [`Next::GaveUp`] when a sign-out of the
    /// profile still ran after [`MAX_SIGN_OUT_WAITS`] waits; the caller then
    /// abandons the pending sign-in.
    pub fn finish(&mut self, result: Result<BackendStep, FailureKind>) -> Next {
        let in_totp = self.stage == Stage::Verifying;
        if !matches!(
            result,
            Ok(BackendStep::SigningOut) | Err(FailureKind::SignOutPending)
        ) {
            self.sign_out_waits = 0;
        }
        match result {
            Ok(BackendStep::Connected(info)) => {
                *self = Self::default();
                Next::Connected(info)
            }
            Ok(BackendStep::NeedsTotp) => {
                self.stage = Stage::Totp;
                self.error = None;
                Next::Show
            }
            Ok(BackendStep::Certificate(prompt)) => {
                self.stage = Stage::Certificate(prompt);
                self.error = None;
                Next::Show
            }
            Ok(BackendStep::SigningOut) | Err(FailureKind::SignOutPending) => {
                self.sign_out_waits = self.sign_out_waits.saturating_add(1);
                if self.sign_out_waits >= MAX_SIGN_OUT_WAITS {
                    self.sign_out_waits = 0;
                    self.stage = Stage::Form;
                    self.error = Some(Key::ErrorSessionFailed);
                    return Next::GaveUp;
                }
                self.stage = Stage::SigningOut;
                self.error = None;
                Next::RetryConnect
            }
            Ok(BackendStep::NotConnected(kind)) => {
                self.stage = Stage::Form;
                self.error = Some(failure_text(kind, false));
                Next::Show
            }
            Err(kind) => {
                self.stage = if in_totp { Stage::Totp } else { Stage::Form };
                self.error = Some(failure_text(kind, in_totp));
                Next::Show
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::SessionId;

    fn info() -> SignedInfo {
        SignedInfo {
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

    #[test]
    fn totp_then_signing_out_then_connected() {
        let mut f = ConnectFlow::new();
        f.submit("h", "u", "p");
        assert_eq!(f.finish(Ok(BackendStep::NeedsTotp)), Next::Show);
        assert!(!f.submit_totp("12345"));
        assert_eq!(f.error(), Some(Key::TotpInvalidCode));
        assert!(f.submit_totp("ABCDE-12345"));
        // A refused code keeps the code form.
        f.finish(Err(FailureKind::InvalidCredentials));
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
            f.finish(Ok(BackendStep::NotConnected(FailureKind::Unreachable))),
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
        f.finish(Err(FailureKind::Unreachable));
        assert_eq!(
            (f.stage(), f.error()),
            (&Stage::Form, Some(Key::ErrorUnreachable))
        );
    }
}
