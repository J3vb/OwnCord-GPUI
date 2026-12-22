//! What a changed or deleted account does to the saved sign-in: the
//! remembered password follows a password change, a new username goes to
//! the saved server, and an account that signed out everywhere or was
//! deleted leaves this PC as a log out does.

use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use owncord_client::account::{AccountHooks, BoxFuture};
use owncord_client::types::{SecretString, SessionId};
use owncord_client::{ProfileError, TeardownKind};

use super::{ClientConnect, Live};

/// The hooks of one signed-in account; they know it by its server and user,
/// so they still work when its session ended in the meantime.
struct Hooks {
    backend: ClientConnect,
    account: Live,
}

impl ClientConnect {
    /// The hooks for the account signed in on `session`; `None` once it is
    /// not live.
    pub fn account_hooks(&self, session: SessionId) -> Option<Arc<dyn AccountHooks>> {
        let live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let account = live.iter().find(|l| l.session == session)?.clone();
        Some(Arc::new(Hooks {
            backend: self.clone(),
            account,
        }))
    }
}

impl Hooks {
    fn remembered(&self) -> bool {
        self.backend.remembers(&self.account)
    }

    async fn follow_password(&self, new: SecretString) {
        let (Some(user), true) = (self.account.user, self.remembered()) else {
            return;
        };
        let key = &self.account.key;
        let flow = self.backend.flow().await;
        let saved = flow.save_password(key, user, new).await;
        // A log out while it was saved must not leave it behind.
        if saved && self.remembered() {
            return;
        }
        flow.drop_password(key, user).await;
        if self.remembered() {
            tracing::warn!("the new password was not saved: this PC asks for it next time");
            report(self.backend.profiles.set_login(key, None, false));
        }
    }

    async fn leave(&self) {
        let session = self.account.session;
        if self.backend.forget_login(session).is_some() {
            self.backend.end_sign_in(session).await;
        }
    }

    async fn remove(&self) {
        let (backend, account) = (&self.backend, &self.account);
        let last = {
            let mut live = backend.live.lock().unwrap_or_else(PoisonError::into_inner);
            live.retain(|l| l.session != account.session);
            live.is_empty()
        };
        if last {
            backend.deleted.store(true, Ordering::SeqCst);
        }
        if let Some(user) = account.user {
            report(backend.profiles.drop_account(&account.key, user));
        }
        backend
            .client
            .teardown(account.session, TeardownKind::Forget)
            .await;
        // The session may have ended by itself while the server deleted the
        // account; then the teardown found nothing to remove.
        if let Some(user) = account.user {
            let flow = backend.flow().await;
            if !flow.forget_accounts(&account.key, &[user]).await {
                tracing::warn!("a deleted account's keychain entries were not all deleted");
            }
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
            let (profiles, key) = (&self.backend.profiles, &self.account.key);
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
