//! What the tests of the app look into.

use owncord_proto::UserId;

use super::{Keep, Running, SignIns, Target};
use crate::signin::SignedIn;

impl SignIns {
    /// A new attempt, as the next sign-in makes one.
    #[must_use]
    pub fn new_attempt(&self) -> Self {
        self.fresh()
    }

    /// The newest attempt.
    #[must_use]
    pub fn newest_attempt(&self) -> Self {
        self.current()
    }

    /// Whether this attempt holds nothing.
    #[must_use]
    pub fn nothing_pending(&self) -> bool {
        self.with(|s| {
            s.target.is_none()
                && s.resume.is_none()
                && s.totp.is_none()
                && s.signed.is_none()
                && s.cert.is_none()
                && s.phone.is_none()
                && matches!(s.keep, Keep::Nothing)
        })
    }

    /// Whether a step of this attempt can be sent again.
    #[must_use]
    pub fn step_pending(&self) -> bool {
        self.with(|s| s.resume.is_some())
    }

    /// Makes this attempt hold a sign-in that waits to connect.
    pub fn hold_signed_in(&self, target: Target, signed: SignedIn) {
        self.with(|s| {
            s.target = Some(target);
            s.signed = Some(signed);
        });
    }

    /// The account whose saved password this attempt sent.
    #[must_use]
    pub fn saved_from(&self) -> Option<UserId> {
        self.with(|s| s.saved_from)
    }

    /// Sets [`Self::saved_from`].
    pub fn set_saved_from(&self, user: Option<UserId>) {
        self.with(|s| s.saved_from = user);
    }

    /// Counts a step of the newest attempt as running until the result is
    /// dropped.
    #[must_use]
    pub fn hold_step(&self) -> impl Drop {
        Running::start(self.newest())
    }
}
