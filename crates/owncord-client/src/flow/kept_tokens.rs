//! Where the token of a sign-in is: in the keychain when it is to come back,
//! else in memory until the app quits.

use std::collections::HashMap;
use std::sync::{MutexGuard, PoisonError};

use owncord_platform::{AccountKind, KeychainAccount};
use owncord_proto::UserId;
use secrecy::{ExposeSecret as _, SecretString};

use super::{FORGET_LOGOUT, SignInFlow};

impl SignInFlow {
    pub(super) fn session_tokens(&self) -> MutexGuard<'_, HashMap<(String, UserId), SecretString>> {
        let held = self.session_tokens.lock();
        held.unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops the sign-in token of `user` at the server `key`, from memory
    /// and the keychain. Returns whether it is gone.
    pub async fn forget_token(&self, key: &str, user: UserId) -> bool {
        self.session_tokens().remove(&(key.to_owned(), user));
        let Some(keychain) = self.keychain() else {
            return true;
        };
        match KeychainAccount::new(AccountKind::Token, user, key) {
            Ok(account) => keychain.delete(&account).await.is_ok(),
            Err(_) => false,
        }
    }

    /// Takes the token of `user` out of the keychain and keeps it for this
    /// run only. Returns whether the keychain has it no more; without one
    /// nothing can be said, so `false`.
    pub async fn keep_for_run(&self, key: &str, user: UserId) -> bool {
        let Some(keychain) = self.opened_keychain().await else {
            return false;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Token, user, key) else {
            return false;
        };
        if let Ok(Some(token)) = keychain.get(&account).await {
            self.session_tokens().insert((key.to_owned(), user), token);
        }
        let gone = keychain.delete(&account).await;
        if let Err(e) = &gone {
            tracing::warn!(error = %e, "the token was not removed from the keychain");
        }
        gone.is_ok()
    }

    /// Puts the token of `user` that was to last this run only into the
    /// keychain. Returns whether it is there.
    pub async fn keep_session(&self, key: &str, user: UserId) -> bool {
        let id = (key.to_owned(), user);
        let held = self.session_tokens().get(&id).cloned();
        let (Some(token), Some(keychain)) = (held, self.opened_keychain().await) else {
            return false;
        };
        let Ok(account) = KeychainAccount::new(AccountKind::Token, user, key) else {
            return false;
        };
        if let Err(e) = keychain.set(&account, token).await {
            tracing::warn!(error = %e, "the session could not be kept");
            // A write that is only late must not stay behind.
            keychain.delete(&account).await.ok();
            return false;
        }
        self.session_tokens().remove(&id);
        true
    }

    /// Files the token of the sign-in of `user` that just connected: it is
    /// held for this run unless the keychain has it, which is what comes
    /// back. A sign-in held for this run that it replaces is ended.
    pub(super) async fn file_token<F: Future<Output = ()>>(
        &self,
        key: &str,
        user: UserId,
        token: SecretString,
        token_saved: bool,
        kept_as_remembered: bool,
        logout: impl FnOnce(SecretString) -> F,
    ) -> bool {
        let id = (key.to_owned(), user);
        let held = self.session_tokens().remove(&id);
        // A token that was held was never in the keychain.
        let in_keychain = token_saved || (kept_as_remembered && held.is_none());
        let replaced = held.filter(|old| old.expose_secret() != token.expose_secret());
        if !in_keychain {
            self.forget_token(key, user).await;
            self.session_tokens().insert(id, token);
        }
        if let Some(old) = replaced {
            let _ = tokio::time::timeout(FORGET_LOGOUT, logout(old)).await;
        }
        in_keychain
    }

    /// Ends on their servers the sign-ins kept for this run only; called at
    /// quit. A remembered one is not among them. A server that does not
    /// answer is given up on.
    pub async fn end_run_sessions(&self) {
        self.end_run_sessions_with(|key, token| {
            let target = self.target(&key);
            async move {
                if let Ok(target) = target {
                    let _ = target.transport.logout(&token).await;
                }
            }
        })
        .await;
    }

    pub(super) async fn end_run_sessions_with<F>(&self, logout: impl Fn(String, SecretString) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let held: Vec<_> = self.session_tokens().drain().collect();
        let mut ends = tokio::task::JoinSet::new();
        for ((key, _), token) in held {
            ends.spawn(tokio::time::timeout(FORGET_LOGOUT, logout(key, token)));
        }
        while ends.join_next().await.is_some() {}
    }
}
