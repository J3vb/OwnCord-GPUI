#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use owncord_platform::{
    AccountKind, Keychain, KeychainAccount, KeyringBackend, PlatformError, SecretBackend,
};
use owncord_proto::SessionId;
use owncord_transport::{AddrPolicy, PinStore, TransportError};
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::ExposeSecret as _;

use super::*;
use crate::flow::sign_ins::Live;
use crate::flow::{FailureKind, FlowError, SignInFlow};
use crate::test_support::saved_profiles;
use crate::{Client, ClientTimings, ProfileStore};

/// An address where nothing answers.
const KEY: &str = "127.0.0.1:1";

/// A keychain that refuses everything while it is locked.
struct Lockable {
    locked: AtomicBool,
    store: KeyringBackend,
}

impl Lockable {
    fn open(&self) -> Result<&KeyringBackend, PlatformError> {
        if self.locked.load(Ordering::SeqCst) {
            return Err(PlatformError::Unavailable("locked"));
        }
        Ok(&self.store)
    }
}

impl SecretBackend for Lockable {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        self.open()?.get(account)
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.open()?.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.open()?.delete(account)
    }
}

struct Pc {
    client: Client,
    lock: Arc<Lockable>,
    keychain: Keychain,
    flow: Arc<SignInFlow>,
    profiles: Arc<ProfileStore>,
    sign_ins: SignIns,
}

impl Pc {
    fn new() -> Self {
        let lock = Arc::new(Lockable {
            locked: AtomicBool::new(false),
            store: KeyringBackend::in_memory().unwrap(),
        });
        let keychain = Keychain::new(Arc::clone(&lock) as Arc<dyn SecretBackend>);
        Self::with(lock, keychain.clone(), Some(keychain))
    }

    fn without_keychain() -> Self {
        let pc = Self::new();
        Self::with(pc.lock, pc.keychain, None)
    }

    fn with(lock: Arc<Lockable>, keychain: Keychain, opened: Option<Keychain>) -> Self {
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let pins = Arc::new(PinStore::new(None));
        let flow = Arc::new(SignInFlow::new(pins, opened, AddrPolicy::default()));
        let profiles = Arc::new(saved_profiles());
        let steps = Arc::clone(&flow) as Arc<dyn SignInSteps>;
        let sign_ins = SignIns::with_steps(client.handle(), steps, Arc::clone(&profiles));
        Self {
            client,
            lock,
            keychain,
            flow,
            profiles,
            sign_ins,
        }
    }

    fn lock(&self, locked: bool) {
        self.lock.locked.store(locked, Ordering::SeqCst);
    }

    /// `name` signed in to the server with Auto connect alone.
    async fn keeps_the_session_of(&self, user: UserId, name: &str) {
        self.signed_in(user, name);
        self.profiles.set_session_login(KEY, user).unwrap();
        self.keychain.set(&token(user), name.into()).await.unwrap();
    }

    fn signed_in(&self, user: UserId, name: &str) {
        (self.profiles.remember(KEY, KEY, name, Some(user), 1)).unwrap();
    }

    /// `user` has a session open.
    fn is_open(&self, user: UserId) {
        let account = Live {
            key: KEY.to_owned(),
            user: Some(user),
        };
        let session = SessionId::new(1).unwrap();
        self.client.handle().note_sign_in(session, account);
    }

    async fn in_keychain(&self, user: UserId) -> bool {
        self.keychain.get(&token(user)).await.unwrap().is_some()
    }

    /// Whether the session of `user` ends when the app quits.
    fn ends_at_quit(&self, user: UserId) -> bool {
        let held = self.flow.session_tokens();
        held.get(&(KEY.to_owned(), user))
            .is_some_and(|t| !t.expose_secret().is_empty())
    }

    /// The accounts whose sign-in is still to be removed.
    fn unremoved(&self) -> Vec<UserId> {
        let left = self.profiles.leftovers().into_iter();
        left.filter(|l| l.parts.login).map(|l| l.user).collect()
    }

    async fn launch(&self) -> FailureKind {
        let answer = self.sign_ins.launch(KEY).await;
        answer.unwrap().err().unwrap().kind
    }
}

fn token(user: UserId) -> KeychainAccount {
    KeychainAccount::new(AccountKind::Token, user, KEY).unwrap()
}

fn id(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

/// Only a keychain that answers can say that a session is over. One that is
/// locked or not there yet is a reason to ask again.
#[tokio::test(flavor = "multi_thread")]
async fn a_launch_waits_for_a_keychain_that_does_not_answer() {
    let alice = id(1);
    let pc = Pc::new();
    pc.keeps_the_session_of(alice, "alice").await;
    pc.lock(true);
    assert_eq!(pc.launch().await, FailureKind::Keychain);
    pc.lock(false);
    assert!(pc.in_keychain(alice).await);
    assert!(pc.profiles.list()[0].auto_login);

    let none = Pc::without_keychain();
    none.keeps_the_session_of(alice, "alice").await;
    assert_eq!(none.launch().await, FailureKind::Keychain);

    let empty = Pc::new();
    empty.signed_in(alice, "alice");
    empty.profiles.set_session_login(KEY, alice).unwrap();
    assert_eq!(empty.launch().await, FailureKind::SignInAgain);
}

/// A server keeps one account: the session kept for the one before is removed
/// after the sign-in, also when the new one is not kept.
#[tokio::test(flavor = "multi_thread")]
async fn an_account_that_is_replaced_is_kept_no_longer() {
    let (alice, bob) = (id(1), id(2));
    let pc = Pc::new();
    pc.keeps_the_session_of(alice, "alice").await;
    pc.signed_in(bob, "bob");
    let kept = pc
        .sign_ins
        .keep_login(&*pc.flow, KEY, Some(bob), Keep::Nothing, (false, false));
    assert!(kept.await);
    assert_eq!(pc.profiles.list()[0].remembered, None);
    assert_eq!(pc.unremoved(), [alice]);
    pc.sign_ins.retry_removals().expect("one is left").await;
    assert!(!pc.in_keychain(alice).await && !pc.ends_at_quit(alice));
    assert_eq!(pc.unremoved(), []);
}

/// Edge case: the keychain fails while Auto connect is turned off.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_the_keychain_did_not_let_go_is_removed_at_the_next_start() {
    let alice = id(1);
    let pc = Pc::new();
    pc.keeps_the_session_of(alice, "alice").await;
    pc.lock(true);
    assert!(!pc.sign_ins.set_auto_login(KEY, false).await);
    pc.lock(false);
    assert!(pc.in_keychain(alice).await);
    assert_eq!(pc.unremoved(), [alice]);

    pc.sign_ins.retry_removals().expect("one is left").await;
    assert!(!pc.in_keychain(alice).await);
    assert_eq!(pc.unremoved(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn auto_connect_turned_off_and_on_leaves_no_removal_behind() {
    let alice = id(1);
    let pc = Pc::new();
    pc.keeps_the_session_of(alice, "alice").await;
    pc.is_open(alice);
    assert!(!pc.sign_ins.set_auto_login(KEY, false).await);
    assert!(!pc.in_keychain(alice).await && pc.ends_at_quit(alice));
    assert_eq!(pc.unremoved(), []);

    // One that could not be removed, and is wanted again.
    pc.profiles.leave(KEY, alice, Parts::LOGIN);
    assert_eq!(pc.unremoved(), [alice]);
    pc.profiles.set_session_login(KEY, alice).unwrap();
    assert_eq!(pc.unremoved(), []);
}

/// A recovery changes the password only: without one saved there is nothing
/// to forget.
#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_leaves_auto_connect_without_a_password_alone() {
    let alice = id(1);
    let pc = Pc::new();
    pc.keeps_the_session_of(alice, "alice").await;
    pc.sign_ins.forget_old_password(KEY, "Alice").await;
    let server = pc.profiles.list().remove(0);
    assert!(server.auto_login && server.remembered == Some(alice));

    pc.profiles.set_login(KEY, Some(alice), true).unwrap();
    pc.sign_ins.forget_old_password(KEY, "Alice").await;
    assert_eq!(pc.profiles.list()[0].remembered, None);
}

/// A website carries no recovery out. A server that worked before may have,
/// behind the page a filter showed.
#[tokio::test(flavor = "multi_thread")]
async fn a_recovery_answered_by_a_website_says_so() {
    let pc = Pc::new();
    let answer = || {
        let target = pc.flow.target(KEY).unwrap();
        pc.sign_ins.with(|s| s.target = Some(target));
        let page = TransportError::WebPage { status: 200 };
        let e = FlowError::of_change(page.into());
        pc.sign_ins.stopped(&e).err().unwrap().kind
    };
    assert_eq!(answer(), FailureKind::NotOwnCord);
    pc.signed_in(id(1), "alice");
    assert_eq!(answer(), FailureKind::Unconfirmed);
}
