//! What outlives a sign-in: the password, the session alone, or nothing, and
//! whether the server is signed in to at launch.

use std::future::Future;

use owncord_proto::UserId;
use secrecy::SecretString;

use super::{KeepChoice, Removed, SavedPassword, SignInSteps, SignIns, Target};
use crate::leftovers::Parts;

/// The Remember password and Auto connect choice of an attempt.
#[derive(Default)]
pub(super) enum Keep {
    /// Remember nothing; a password remembered before is forgotten.
    #[default]
    Nothing,
    /// Whatever was chosen before stays.
    AsItWas,
    /// The password remembered before stays; sign in at launch when `auto`.
    Saved { auto: bool },
    /// Remember this password, and sign in at launch when `auto`.
    Password { password: SecretString, auto: bool },
    /// Sign in at launch with the session alone; a password remembered
    /// before is forgotten.
    Session,
}

impl Keep {
    pub(super) fn chosen(choice: KeepChoice, password: &SecretString) -> Self {
        if choice.remember {
            return Self::Password {
                password: password.clone(),
                auto: choice.auto_login,
            };
        }
        Self::without_password(choice.auto_login)
    }

    /// What is kept with Remember password cleared.
    pub(super) fn without_password(auto: bool) -> Self {
        if auto { Self::Session } else { Self::Nothing }
    }
}

impl SignIns {
    /// Turns Auto connect on or off for the saved server `key` and answers
    /// whether it is on now. An account whose password is not remembered
    /// stays signed in for as long as it is on: off, its session ends with
    /// this run; on, the session of this run is kept.
    pub fn set_auto_login(
        &self,
        key: &str,
        on: bool,
    ) -> impl Future<Output = bool> + Send + 'static {
        let server = self.profiles.list().into_iter().find(|s| s.key == key);
        let now = self.profiles.set_auto_login(key, on).unwrap_or(false);
        let (this, key) = (self.clone(), key.to_owned());
        async move {
            let Some(server) = server else { return now };
            match (server.remembered, server.accounts.last()) {
                // The list names it now: what does not go is tried again.
                (Some(user), _) if server.session_only && !now => {
                    this.remove_left(vec![(key, user)]).await;
                }
                (None, Some(&user)) if on => return this.keep_session(&key, user).await,
                _ => {}
            }
            now
        }
    }

    /// Keeps the session of `user` at `key`, which was to end with this run.
    /// A list that is not saved could never name it to remove it again.
    async fn keep_session(&self, key: &str, user: UserId) -> bool {
        if !self.profiles.is_saved() {
            return false;
        }
        let flow = self.flow().await;
        let _keeping = self.removals.read().await;
        if !flow.keep_session(key, user).await {
            return false;
        }
        // A log out meanwhile must not leave it behind.
        let live = self.client.is_signed_in_as(key, user);
        if live && self.profiles.set_session_login(key, user).is_ok() {
            return true;
        }
        self.take_login(&*flow, key, user, live).await;
        false
    }

    /// Removes the login of `user` at `key`, which is not kept after all;
    /// with a `live` session its token lasts for this run. What stays is
    /// noted, to be tried again.
    async fn take_login(&self, flow: &dyn SignInSteps, key: &str, user: UserId, live: bool) {
        match flow.remove_login(key, user, live).await {
            Removed::All => self.profiles.removed(key, user, Parts::LOGIN),
            // Nothing was saved now, and what was is noted.
            Removed::Unasked => {}
            Removed::Failed => self.profiles.leave(key, user, Parts::LOGIN),
        }
    }

    /// Whether the sign-in of `user` is to outlive this run: Remember
    /// password or Auto connect was ticked, now or when the account was
    /// saved. A list that is not saved could never name it to remove it
    /// again, so then only an account the list on the disk has counts.
    pub(super) fn keeps(&self, target: &Target, user: Option<UserId>) -> bool {
        let known = || {
            (self.profiles.list().iter())
                .any(|p| p.key == target.key().as_str() && p.remembered == user)
        };
        self.with(|s| match s.keep {
            Keep::Password { .. } | Keep::Session => self.profiles.is_saved() || known(),
            Keep::Saved { .. } => true,
            Keep::Nothing => false,
            Keep::AsItWas => known(),
        })
    }

    /// Remembers (or forgets) the password of the account that just
    /// connected, after `connect` returned `Ok` (section 3.5), and records
    /// the choice on the saved server. It is remembered only with `keeps`
    /// ([`Self::keeps`]). The login of another account kept before is noted,
    /// to be removed after this sign-in.
    /// When the server did not name the account, nothing is remembered.
    /// A save that failed (or timed out and may still land) is followed by
    /// a delete, which the keychain's per-account lock orders after it.
    /// With Auto connect alone the session is kept, when the keychain has it
    /// (`token_saved`), and no password.
    /// Returns `false` when something was to be kept and is not.
    pub(super) async fn keep_login(
        &self,
        flow: &dyn SignInSteps,
        key: &str,
        user: Option<UserId>,
        keep: Keep,
        (keeps, token_saved): (bool, bool),
    ) -> bool {
        if matches!(keep, Keep::AsItWas) {
            return true;
        }
        let wanted = !matches!(keep, Keep::Nothing);
        let session_only = matches!(keep, Keep::Session);
        let (saved, auto) = match (user, keep) {
            // Not with a password that stays behind.
            (Some(u), Keep::Session) if token_saved => (flow.drop_password(key, u).await, true),
            (Some(u), Keep::Password { password, auto }) if keeps => {
                (flow.save_password(key, u, password).await, auto)
            }
            // A sign-out may have removed it while this sign-in ran.
            (Some(u), Keep::Saved { auto }) => {
                let found = flow.saved_password(key, u).await;
                (!matches!(found, SavedPassword::Missing), auto)
            }
            _ => (false, false),
        };
        let remembered = user.filter(|_| saved);
        let recorded = match remembered {
            Some(u) if session_only => self.profiles.set_session_login(key, u),
            _ => self.profiles.set_login(key, remembered, auto),
        };
        if let Err(e) = recorded {
            tracing::warn!(error = %e, "the sign-in choice was not saved");
        }
        let saved = saved && recorded.is_ok();
        if let (false, Some(u)) = (saved, user) {
            // Not remembered: the token lasts this run only.
            self.take_login(flow, key, u, true).await;
        }
        saved || !wanted
    }
}

#[cfg(test)]
mod tests;
