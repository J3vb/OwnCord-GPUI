//! What outlives a sign-in: the password, the session alone, or nothing, and
//! whether the server is signed in to at launch.

use std::future::Future;

use owncord_proto::UserId;
use secrecy::SecretString;

use super::{KeepChoice, SavedPassword, SignInSteps, SignIns, Target};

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
                (Some(user), _) if server.session_only && !now => {
                    let flow = this.flow().await;
                    this.keep_no_longer(&*flow, &key, user).await;
                }
                (None, Some(&user)) if on => return this.keep_session(&key, user).await,
                _ => {}
            }
            now
        }
    }

    /// Nothing kept for `user` at `key` outlasts this run. What the keychain
    /// holds on to is marked, as by a log out, and goes at the next start.
    pub(in crate::flow) async fn keep_no_longer(
        &self,
        flow: &dyn SignInSteps,
        key: &str,
        user: UserId,
    ) {
        // Marked before anything runs, so a quit in between is caught up on.
        let _ = self.profiles.set_unremoved(key, user, true);
        let password = flow.drop_password(key, user).await;
        if flow.keep_for_run(key, user).await && password {
            let _ = self.profiles.set_unremoved(key, user, false);
        }
    }

    /// Keeps the session of `user` at `key`, which was to end with this run.
    async fn keep_session(&self, key: &str, user: UserId) -> bool {
        let flow = self.flow().await;
        if !flow.keep_session(key, user).await {
            return false;
        }
        // A log out meanwhile must not leave it behind.
        if !self.client.is_signed_in_to(key) {
            flow.forget_token(key, user).await;
            return false;
        }
        if self.profiles.set_session_login(key, user).is_err() {
            flow.keep_for_run(key, user).await;
            return false;
        }
        true
    }

    /// Whether the sign-in of `user` is to outlive this run: Remember
    /// password or Auto connect was ticked, now or when the account was
    /// saved.
    pub(super) fn keeps(&self, target: &Target, user: Option<UserId>) -> bool {
        self.with(|s| match s.keep {
            Keep::Password { .. } | Keep::Saved { .. } | Keep::Session => true,
            Keep::Nothing => false,
            Keep::AsItWas => (self.profiles.list().iter())
                .any(|p| p.key == target.key().as_str() && p.remembered == user),
        })
    }

    /// Remembers (or forgets) the password of the account that just
    /// connected, after `connect` returned `Ok` (section 3.5), and records
    /// the choice on the saved server. What was kept before for another
    /// account of the server is kept no longer.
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
        token_saved: bool,
    ) -> bool {
        if matches!(keep, Keep::AsItWas) {
            return true;
        }
        let wanted = !matches!(keep, Keep::Nothing);
        let session_only = matches!(keep, Keep::Session);
        let (saved, auto) = match (user, keep) {
            (Some(_), Keep::Session) => (token_saved, true),
            (Some(u), Keep::Password { password, auto }) => {
                (flow.save_password(key, u, password).await, auto)
            }
            // A sign-out may have removed it while this sign-in ran.
            (Some(u), Keep::Saved { auto }) => {
                let found = flow.saved_password(key, u).await;
                (!matches!(found, SavedPassword::Missing), auto)
            }
            _ => (false, false),
        };
        if let (true, Some(u)) = (!saved || session_only, user) {
            flow.drop_password(key, u).await;
        }
        let remembered = user.filter(|_| saved);
        let set = match remembered {
            Some(u) if session_only => self.profiles.set_session_login(key, u),
            _ => self.profiles.set_login(key, remembered, auto),
        };
        match set {
            Ok(Some(before)) if Some(before) != user => {
                self.keep_no_longer(flow, key, before).await;
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, "the sign-in choice was not saved");
                if let Some(u) = remembered {
                    flow.drop_password(key, u).await;
                }
                if wanted && let Some(u) = user {
                    flow.keep_for_run(key, u).await;
                }
                return !wanted;
            }
        }
        if wanted
            && !saved
            && let Some(u) = user
        {
            // Not remembered after all: the token lasts this run only.
            if token_saved {
                self.keep_no_longer(flow, key, u).await;
            } else {
                flow.keep_for_run(key, u).await;
            }
        }
        saved || !wanted
    }
}

#[cfg(test)]
mod tests;
