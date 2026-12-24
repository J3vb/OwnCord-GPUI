//! Taking secrets and folders of accounts off this PC: the removals of
//! [`SignInFlow`], and [`SignIns`] working off the list of what is left
//! ([`crate::leftovers`]) after a log out, a removed server, a sign-in and at
//! each start.

use std::time::Duration;

use owncord_platform::{AccountKind, KeychainAccount};
use owncord_proto::UserId;
use secrecy::SecretString;
use tokio::time::Instant;

use super::{FORGET_LOGOUT, SecretStore, SignInFlow, SignIns, same_secret};
use crate::leftovers::Parts;

/// After this long the rest of the list waits for the next time: a keychain
/// that hangs would hold up every account, and the sign-ins with them.
const ROUND: Duration = Duration::from_secs(30);

/// How far a removal got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// Nothing is left.
    All,
    /// Nothing is left where it could be looked. The system keychain does
    /// not open, and may hold something from an earlier run.
    Unasked,
    /// Something did not go.
    Failed,
}

impl SignInFlow {
    /// What a removal comes to in which everything asked for `went`.
    pub(super) fn reached(&self, went: bool) -> Removed {
        if !went {
            Removed::Failed
        } else if self.has_system_keychain() {
            Removed::All
        } else {
            Removed::Unasked
        }
    }

    /// Removes the token and the remembered password of `user` at the server
    /// `key`. With a session that runs (`live`) the token moves to memory and
    /// lasts for this run; a token of no running session is ended on the
    /// server beside this, if it answers in time.
    pub async fn remove_login(&self, key: &str, user: UserId, live: bool) -> Removed {
        let end = |token| self.end_beside(key, token);
        self.remove_login_with(key, user, live, end).await
    }

    pub(super) async fn remove_login_with(
        &self,
        key: &str,
        user: UserId,
        live: bool,
        end: impl FnOnce(SecretString),
    ) -> Removed {
        let Some(keychain) = self.keychain() else {
            return Removed::Unasked;
        };
        let entry = |kind| KeychainAccount::new(kind, user, key);
        let (Ok(token), Ok(password)) = (entry(AccountKind::Token), entry(AccountKind::Password))
        else {
            return Removed::Failed;
        };
        // Asked for in this order, which the keychain keeps, and together, so
        // one that hangs is waited for once.
        let (found, token, password) = tokio::join!(
            keychain.get(&token),
            keychain.delete(&token),
            keychain.delete(&password)
        );
        if let Ok(Some(found)) = found
            && let Some(old) = self.keep_or_give(key, user, live, found)
        {
            end(old);
        }
        self.reached(token.is_ok() && password.is_ok())
    }

    /// Holds `found` as the token of a `live` session that has none in
    /// memory; gives back a token that no session here uses.
    fn keep_or_give(
        &self,
        key: &str,
        user: UserId,
        live: bool,
        found: SecretString,
    ) -> Option<SecretString> {
        let id = (key.to_owned(), user);
        let mut held = self.session_tokens();
        match held.get(&id) {
            Some(now) if same_secret(now, &found) => None,
            None if live => {
                held.insert(id, found);
                None
            }
            _ => Some(found),
        }
    }

    /// Ends the sign-in of `token` at the server `key` on its own task: a
    /// server that does not answer holds nothing up.
    pub(super) fn end_beside(&self, key: &str, token: SecretString) {
        let (flow, key) = (self.clone(), key.to_owned());
        // detached: ends after `FORGET_LOGOUT`; without it the sign-in runs out
        // at the server.
        tokio::spawn(async move {
            let _ = tokio::time::timeout(FORGET_LOGOUT, flow.logout(&key, token)).await;
        });
    }
}

impl SignIns {
    /// Removes what earlier log outs, removed servers and replaced accounts
    /// left; `None` when nothing is left.
    pub fn retry_removals(&self) -> Option<impl Future<Output = ()> + Send + 'static> {
        let left = self.profiles.leftovers();
        if left.is_empty() {
            return None;
        }
        let this = self.clone();
        Some(async move {
            let accounts = left.into_iter().map(|l| (l.key, l.user)).collect();
            if !this.remove_left(accounts).await {
                tracing::warn!("some of what is left of older sign-ins could not be removed");
            }
        })
    }

    /// Starts [`Self::retry_removals`] beside what goes on.
    pub(super) fn catch_up(&self) {
        if let Some(removals) = self.retry_removals() {
            // detached: ends with the list; without it the next start tries again.
            tokio::spawn(removals);
        }
    }

    /// Removes what is left of `accounts`, each a server's key and a user.
    /// `false` when the user should know that something stayed: it could not
    /// be removed, or it is a remembered sign-in in a keychain that does not
    /// open. That is tried again later.
    pub(super) async fn remove_left(&self, accounts: Vec<(String, UserId)>) -> bool {
        let flow = self.flow().await;
        // Asks a keychain that did not open before, once and while nobody
        // waits for it.
        let nowhere = flow.secret_store().await == SecretStore::Nowhere;
        let started = Instant::now();
        let mut clean = true;
        for (key, user) in accounts {
            if started.elapsed() > ROUND {
                return false;
            }
            let _alone = self.removals.write().await;
            // A sign-in since then took back what it uses.
            let Some(parts) = self.profiles.left_of(&key, user) else {
                continue;
            };
            let live = self.client.is_signed_in_as(&key, user);
            let (removed, done) = if live || parts == Parts::LOGIN {
                if !parts.login {
                    continue;
                }
                (flow.remove_login(&key, user, live).await, Parts::LOGIN)
            } else if parts.identity {
                (flow.forget_accounts(&key, &[user]).await, Parts::ALL)
            } else {
                (flow.remove_sign_in(&key, user).await, Parts::SIGN_IN)
            };
            match removed {
                Removed::All => self.profiles.removed(&key, user, done),
                Removed::Unasked => clean &= !(nowhere && parts.login),
                Removed::Failed => clean = false,
            }
        }
        clean
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use owncord_persist::AppPaths;
    use owncord_platform::PlatformError;
    use owncord_platform::keychain::{Keychain, KeyringBackend, SecretBackend};
    use owncord_transport::PinStore;
    use owncord_voice_api::{FakeVoiceEngine, output_channel};

    use secrecy::ExposeSecret as _;

    use super::*;
    use crate::client::{Client, ClientTimings};
    use crate::flow::SignInNote;
    use crate::persistence::{PersistRoot, Persistence};
    use crate::test_support::Scratch;

    /// Nothing answers there.
    const KEY: &str = "127.0.0.1:9";
    const KINDS: [AccountKind; 4] = [
        AccountKind::Token,
        AccountKind::Password,
        AccountKind::OutboxKey,
        AccountKind::Identity,
    ];

    fn id(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    /// A keychain that can refuse to delete.
    struct Store {
        entries: KeyringBackend,
        stuck: AtomicBool,
    }

    impl SecretBackend for Store {
        fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
            self.entries.get(account)
        }

        fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
            self.entries.set(account, secret)
        }

        fn delete(&self, account: &str) -> Result<(), PlatformError> {
            if self.stuck.load(Ordering::SeqCst) {
                return Err(PlatformError::Backend);
            }
            self.entries.delete(account)
        }
    }

    /// A PC over several starts of the app.
    struct Pc {
        dir: Scratch,
        store: Arc<Store>,
        keychain: Keychain,
    }

    /// One start of the app, with nothing signed in.
    struct Run {
        saved: Persistence,
        sign_ins: SignIns,
        flow: SignInFlow,
        _client: Client,
    }

    impl Pc {
        fn new() -> Self {
            let store = Arc::new(Store {
                entries: KeyringBackend::in_memory().unwrap(),
                stuck: AtomicBool::new(false),
            });
            Self {
                dir: Scratch::new(),
                keychain: Keychain::new(Arc::clone(&store) as _),
                store,
            }
        }

        async fn start(&self, keychain: bool) -> Run {
            let saved = Persistence::open(&PersistRoot::At(self.dir.path().to_owned()));
            let (tx, outputs) = output_channel();
            let engine = Arc::new(FakeVoiceEngine::new(tx));
            let client = Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap();
            let paths = Some(AppPaths::from_root(self.dir.path()));
            let keychain = keychain.then(|| self.keychain.clone());
            let flow = SignInFlow::over(Arc::new(PinStore::new(None)), paths, keychain).await;
            let steps = Arc::new(flow.clone());
            let profiles = Arc::clone(&saved.profiles);
            Run {
                saved,
                sign_ins: SignIns::with_steps(client.handle(), steps, profiles),
                flow,
                _client: client,
            }
        }

        async fn fill(&self, user: UserId, text: &str) {
            for kind in KINDS {
                let entry = KeychainAccount::new(kind, user, KEY).unwrap();
                self.keychain.set(&entry, text.into()).await.unwrap();
            }
        }

        /// What the keychain holds for `user`, in the order of [`KINDS`].
        async fn held(&self, user: UserId) -> [bool; 4] {
            let mut held = [false; 4];
            for (held, kind) in held.iter_mut().zip(KINDS) {
                let entry = KeychainAccount::new(kind, user, KEY).unwrap();
                *held = self.keychain.get(&entry).await.unwrap().is_some();
            }
            held
        }

        fn folder(&self, user: UserId) -> std::path::PathBuf {
            let hash = owncord_crypto::sha256_hex(KEY.as_bytes());
            let paths = AppPaths::from_root(self.dir.path());
            let [folder, _] = paths.account_dirs(&hash, user.get()).unwrap();
            folder
        }
    }

    impl Run {
        fn signed_in(&self, user: UserId, remember: bool) {
            let profiles = &self.saved.profiles;
            (profiles.remember(KEY, KEY, "u", Some(user), 0)).unwrap();
            let remembered = remember.then_some(user);
            profiles.set_login(KEY, remembered, false).unwrap();
        }

        async fn forget(&self) -> Vec<SignInNote> {
            let server = self.saved.profiles.forget(KEY).unwrap();
            self.sign_ins.forget_server(server).await
        }

        async fn retry(&self) {
            if let Some(retry) = self.sign_ins.retry_removals() {
                retry.await;
            }
        }
    }

    /// The keychain does not open in the run that removes the server: the
    /// folders go, and what the keychain holds goes at a start where it opens.
    #[tokio::test]
    async fn a_removed_server_leaves_the_keychain_once_it_opens() {
        let (pc, a, b) = (Pc::new(), id(1), id(2));
        pc.fill(a, "a").await;
        pc.fill(b, "b").await;
        let run = pc.start(false).await;
        run.signed_in(b, false);
        run.signed_in(a, true);
        std::fs::create_dir_all(pc.folder(a)).unwrap();
        assert_eq!(run.forget().await, [SignInNote::ServerNotCleared]);
        assert!(!pc.folder(a).exists());
        assert!(run.saved.profiles.list().is_empty());
        run.retry().await;
        assert_eq!(run.saved.profiles.leftovers().len(), 2);
        run.saved.stop().await;

        let run = pc.start(true).await;
        run.retry().await;
        assert_eq!(pc.held(a).await, [false; 4]);
        assert_eq!(pc.held(b).await, [false; 4]);
        assert!(run.saved.profiles.leftovers().is_empty());
        run.saved.stop().await;
    }

    /// Who never had anything remembered hears nothing of a keychain that is
    /// not there.
    #[tokio::test]
    async fn without_a_keychain_only_a_remembered_sign_in_is_mentioned() {
        let pc = Pc::new();
        let run = pc.start(false).await;
        run.signed_in(id(1), false);
        assert!(run.forget().await.is_empty());
        run.saved.stop().await;
    }

    /// The removal fails while the app runs, and the server's entry is gone
    /// by the next start.
    #[tokio::test]
    async fn a_removal_that_failed_is_done_at_the_next_start() {
        let (pc, a) = (Pc::new(), id(1));
        pc.fill(a, "a").await;
        let run = pc.start(true).await;
        run.signed_in(a, true);
        pc.store.stuck.store(true, Ordering::SeqCst);
        assert_eq!(run.forget().await, [SignInNote::ServerNotCleared]);
        run.saved.stop().await;
        assert_eq!(pc.held(a).await, [true; 4]);

        pc.store.stuck.store(false, Ordering::SeqCst);
        let run = pc.start(true).await;
        assert!(run.saved.profiles.list().is_empty());
        run.retry().await;
        assert_eq!(pc.held(a).await, [false; 4]);
        assert!(run.saved.profiles.leftovers().is_empty());
        run.saved.stop().await;
    }

    /// Edge case: the server is added again and signed in to with the same
    /// account while its removal is under way. What the sign-in saved stays.
    #[tokio::test]
    async fn a_removal_leaves_what_a_new_sign_in_saved() {
        let (pc, a) = (Pc::new(), id(1));
        pc.fill(a, "old").await;
        let run = pc.start(true).await;
        run.signed_in(a, true);
        pc.store.stuck.store(true, Ordering::SeqCst);
        run.forget().await;
        pc.store.stuck.store(false, Ordering::SeqCst);

        let late = run.sign_ins.retry_removals().unwrap();
        let signing_in = Arc::clone(&run.sign_ins.removals).read_owned().await;
        let late = tokio::spawn(late);
        tokio::task::yield_now().await;
        pc.fill(a, "new").await;
        run.signed_in(a, true);
        drop(signing_in);
        late.await.unwrap();
        assert_eq!(pc.held(a).await, [true; 4]);
        assert!(run.saved.profiles.leftovers().is_empty());
        run.saved.stop().await;
    }

    /// Another account of the server is remembered instead: the login of the
    /// one before goes, its folders and other keys stay.
    #[tokio::test]
    async fn the_login_of_a_replaced_account_goes() {
        let (pc, a, b) = (Pc::new(), id(1), id(2));
        pc.fill(a, "a").await;
        let run = pc.start(true).await;
        run.signed_in(a, true);
        std::fs::create_dir_all(pc.folder(a)).unwrap();
        assert!(run.sign_ins.retry_removals().is_none());
        pc.fill(b, "b").await;
        run.signed_in(b, true);
        run.retry().await;
        assert_eq!(pc.held(a).await, [false, false, true, true]);
        assert_eq!(pc.held(b).await, [true; 4]);
        assert!(pc.folder(a).exists());
        assert!(run.saved.profiles.leftovers().is_empty());
        run.saved.stop().await;
    }

    /// The token of a login that goes is ended on the server, unless its
    /// session runs: then it lasts for this run.
    #[tokio::test]
    async fn a_login_that_goes_is_ended_unless_it_runs() {
        let (pc, a) = (Pc::new(), id(1));
        let run = pc.start(true).await;
        let ended = Mutex::new(Vec::new());
        let end = |t: SecretString| ended.lock().unwrap().push(t.expose_secret().to_owned());
        pc.fill(a, "idle").await;
        let gone = run.flow.remove_login_with(KEY, a, false, end).await;
        assert_eq!(gone, Removed::All);
        assert_eq!(*ended.lock().unwrap(), ["idle"]);

        pc.fill(a, "running").await;
        let gone = run.flow.remove_login_with(KEY, a, true, end).await;
        assert_eq!(gone, Removed::All);
        assert_eq!(ended.lock().unwrap().len(), 1);
        let held = run.flow.session_tokens().get(&(KEY.to_owned(), a)).cloned();
        assert_eq!(held.unwrap().expose_secret(), "running");
        assert_eq!(pc.held(a).await, [false, false, true, true]);
        run.saved.stop().await;
    }
}
