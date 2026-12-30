//! What a changed or deleted account does to the saved sign-in: the
//! remembered password follows a password change, a new username goes to
//! the saved server, and an account that signed out everywhere or was
//! deleted leaves this PC as a log out does.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use owncord_proto::SessionId;
use secrecy::SecretString;

use super::SignIns;
use super::sign_ins::Live;
use crate::account::{AccountHooks, BoxFuture};
use crate::client::TeardownKind;
use crate::leftovers::Parts;
use crate::profiles::ProfileError;

/// The hooks of one signed-in account; they know it by its server and user,
/// so they still work when its session ended in the meantime.
struct Hooks {
    sign_ins: SignIns,
    session: SessionId,
    account: Live,
}

impl SignIns {
    /// The hooks for the account signed in on `session`; `None` once it is
    /// not live.
    pub fn account_hooks(&self, session: SessionId) -> Option<Arc<dyn AccountHooks>> {
        let account = self.client.sign_in_of(session)?;
        Some(Arc::new(Hooks {
            sign_ins: self.clone(),
            session,
            account,
        }))
    }
}

impl Hooks {
    fn remembered(&self) -> bool {
        self.sign_ins.remembers_password(&self.account)
    }

    async fn follow_password(&self, new: SecretString) {
        let (Some(user), true) = (self.account.user, self.remembered()) else {
            return;
        };
        let key = &self.account.key;
        let flow = self.sign_ins.flow().await;
        let saved = flow.save_password(key, user, new).await;
        // A log out while it was saved must not leave it behind.
        if saved && self.remembered() {
            return;
        }
        let profiles = &self.sign_ins.profiles;
        if self.remembered() {
            tracing::warn!("the new password was not saved: this PC asks for it next time");
            report(profiles.set_login(key, None, false));
        } else {
            profiles.leave(key, user, Parts::LOGIN);
        }
        self.sign_ins.remove_left(vec![(key.clone(), user)]).await;
    }

    async fn leave(&self) {
        if let Some((session, account)) = self.sign_ins.forget_login(self.session) {
            self.sign_ins.end_sign_in(session, &account).await;
        }
    }

    async fn remove(&self) {
        let (sign_ins, account) = (&self.sign_ins, &self.account);
        sign_ins.client.take_sign_in(self.session);
        // The app goes to the sign-in screen, which says so.
        sign_ins.deleted.store(true, Ordering::SeqCst);
        if let Some(user) = account.user {
            // Noted first, also when its server is not in the list any more.
            sign_ins.profiles.leave(&account.key, user, Parts::ALL);
            report(sign_ins.profiles.drop_account(&account.key, user));
        }
        sign_ins
            .client
            .teardown(self.session, TeardownKind::Forget)
            .await;
        // The session may have ended by itself while the server deleted the
        // account; then the teardown found nothing to remove. What does not
        // go now is tried again later.
        if let Some(user) = account.user
            && !sign_ins
                .remove_left(vec![(account.key.clone(), user)])
                .await
        {
            tracing::warn!("a deleted account's keychain entries were not all deleted");
        }
    }
}

fn report<T>(saved: Result<T, ProfileError>) {
    if let Err(e) = saved {
        tracing::warn!(error = %e, "the saved server was not updated");
    }
}

impl AccountHooks for Hooks {
    fn password_changed(&self, new: &SecretString) -> BoxFuture<'_, ()> {
        Box::pin(self.follow_password(new.clone()))
    }

    fn username_changed(&self, name: &str) -> BoxFuture<'_, ()> {
        if let Some(user) = self.account.user {
            let (profiles, key) = (&self.sign_ins.profiles, &self.account.key);
            report(profiles.rename_account(key, user, name));
        }
        Box::pin(std::future::ready(()))
    }

    fn signed_out(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.leave())
    }

    fn deleted(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.remove())
    }
}
