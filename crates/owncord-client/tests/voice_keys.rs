//! The keys of a call: its security, the E2EE signalling, the voice
//! identity key in the keychain, and a peer's changed key. Loads that take
//! real time are in `identity.rs` instead (G-369).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

mod common;

use common::{
    A, HOST, account, ch, connect_owners, connected, connects, entry, held, notices, params,
    peer_state, server, speak, start, uid, until,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use owncord_client::{
    CallStatus, ClientError, ClientHandle, ClientTimings, IdentityError, KeyChange, PeerPinStore,
    VoiceNotice, load_identity,
};
use owncord_core::VoiceSignal;
use owncord_platform::{AccountKind, Keychain, KeyringBackend, PlatformError, SecretBackend};
use owncord_proto::SessionId;
use owncord_proto::payloads::VoiceStateRow;
use owncord_voice_api::{
    CallOwnership, CallSecurity, DisconnectReason, EngineState, FakeVoiceEngine, IdentitySecret,
    JoinAttempt, MemoryPinBook, OutboundSignal, PeerSecurity, PeerTrust, TEST_IDENTITY_PUBLIC,
    VoiceDirective, VoiceError, VoiceInboundEvent, VoiceOutput, VoiceOutputKind, VoiceOwner,
    test_security,
};
use secrecy::{ExposeSecret, SecretSlice, SecretString};
use serde_json::json;

/// Call security is refused unless its key parses, is the key the session
/// sent in `auth`, and belongs to the signed-in user; a refused set leaves
/// joins refused.
#[tokio::test(start_paused = true)]
async fn call_security_must_match_the_session() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let mut p = params(&server, A);
    p.identity_public_key = Some(TEST_IDENTITY_PUBLIC.to_owned());
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;

    let corrupt = CallSecurity {
        me: uid(7),
        identity: IdentitySecret::new(SecretSlice::from(vec![0_u8; 16])),
        pins: Arc::new(MemoryPinBook::default()),
    };
    assert!(matches!(
        h.set_voice_security(sid, corrupt),
        Err(ClientError::VoiceIdentity)
    ));
    let other_key = CallSecurity {
        identity: IdentitySecret::new(SecretSlice::from(
            owncord_crypto::IdentityKey::generate()
                .unwrap()
                .to_pkcs8()
                .unwrap()
                .to_vec(),
        )),
        ..test_security(uid(7))
    };
    assert!(matches!(
        h.set_voice_security(sid, other_key),
        Err(ClientError::VoiceIdentity)
    ));
    h.voice().on_signal(
        sid,
        VoiceSignal::Resumed {
            me: uid(7),
            after_restart: false,
            away: Duration::ZERO,
        },
    );
    assert!(matches!(
        h.set_voice_security(sid, test_security(uid(8))),
        Err(ClientError::VoiceIdentity)
    ));
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
}

/// `auth_ok` naming another user than the call security was set for drops
/// it: the outstanding join is given up, its token is left on the server
/// and never reaches the engine, and later joins wait for new security.
#[tokio::test(start_paused = true)]
async fn security_for_another_user_is_dropped_with_its_join() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    h.voice().on_signal(
        sid,
        VoiceSignal::Resumed {
            me: uid(9),
            after_restart: false,
            away: Duration::ZERO,
        },
    );
    server.release_voice_tokens();
    until("left on the server", || server.call_of_token(A).is_none()).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(connects(&engine), 0, "the token never reached the engine");
    assert_eq!(h.ownership(sid), CallOwnership::None);
    let voice = h.voice();
    let counters = voice.counters();
    assert_eq!(
        counters
            .security_dropped
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceNotReady)
    ));
    h.shutdown().await;
}

/// E2EE signalling of the held call flows both ways: a peer's announce and
/// offer reach the engine for the held owner, and the engine's frames reach
/// the server. A frame from an owner that no longer holds the call (a
/// superseded join) is never sent.
#[tokio::test(start_paused = true)]
async fn e2ee_signalling_flows_both_ways_for_the_held_call_only() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.inject_to(
        A,
        &json!({"type": "voice_state", "payload": {
            "channel_id": 10, "user_id": 2, "username": "b", "muted": false,
            "deafened": false, "camera": false, "screenshare": false,
            "server_muted": false, "server_deafened": false,
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln", "bound_offers": true,
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_offer", "payload": {
            "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
        }})
        .to_string(),
    );
    until("announce and offer reach the engine", || {
        let d = engine.directives();
        let announce = d.iter().any(|d| {
            matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Announce(a) }
                if *o == owner && a.user == uid(2) && a.bound_offers && &*a.public_key == "a2V5")
        });
        let offer = d.iter().any(|d| {
            matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Offer(p) }
                if *o == owner && p.from == uid(2) && &*p.iv == "aXY=")
        });
        announce && offer
    })
    .await;

    let frame = |owner| VoiceOutput {
        owner,
        kind: VoiceOutputKind::Frame(OutboundSignal::Announce {
            public_key: "bXk=".into(),
            signature: "c2ln".into(),
            identity_public_key: TEST_IDENTITY_PUBLIC.into(),
            video_decode: vec!["vp8".into()],
            key_slots: true,
            bound_offers: true,
        }),
    };
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(owner.join_attempt.0 + 1),
        ..owner
    };
    engine.emit(frame(stale)).await.unwrap();
    engine.emit(frame(owner)).await.unwrap();
    until("the announce is sent", || {
        !server.client_frames_of(A, "voice_e2ee_announce").is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let sent = server.client_frames_of(A, "voice_e2ee_announce");
    assert_eq!(sent.len(), 1, "only the held owner's frame is sent");
    assert_eq!(
        sent[0]["payload"]["identity_public_key"],
        json!(TEST_IDENTITY_PUBLIC)
    );
    assert_eq!(
        h.voice()
            .counters()
            .stale_outputs
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    h.shutdown().await;
}

fn lossy_resync_with_key(engine: &FakeVoiceEngine, owner: VoiceOwner) -> bool {
    engine.directives().iter().any(|d| {
        matches!(d, VoiceDirective::Signal {
            owner: o,
            event: VoiceInboundEvent::Resync { announces, lost: true, .. },
        } if *o == owner
            && announces.iter().any(|a| a.user == uid(2) && &*a.public_key == "a2V5"))
    })
}

/// The engine refuses a peer's announce and offer as busy, and again the
/// resync asked for at once. Engine outputs while it stays full ask for no
/// resync; the retry timer asks at a falling rate. Once the engine has
/// room, a lossy resync with the peer's latest announce reaches it for the
/// held call.
#[tokio::test(start_paused = true)]
async fn call_signals_the_engine_refused_come_back_in_a_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let voice = h.voice();
    let busy = || voice.counters().engine_busy.load(Ordering::SeqCst);
    let asked = || voice.counters().resyncs_asked.load(Ordering::SeqCst);
    let _ = engine.take_directives();
    engine.set_busy(true);
    server.inject_to(A, &peer_state(2));
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_offer", "payload": {
            "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
        }})
        .to_string(),
    );
    until("the signals and a resync were refused", || {
        busy() >= 4 && asked() >= 1
    })
    .await;
    // The retry timer has backed off to its longest wait.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let before = asked();
    for _ in 0..20 {
        engine.emit(speak(owner)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        asked() <= before + 1,
        "engine outputs ask for no resync: {} -> {}",
        before,
        asked()
    );
    let before = asked();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        asked() <= before + 6,
        "at most one ask per second while full: {} -> {}",
        before,
        asked()
    );
    engine.set_busy(false);
    assert!(
        !lossy_resync_with_key(&engine, owner),
        "the busy engine took nothing"
    );
    until("a resync with the peer's key", || {
        lossy_resync_with_key(&engine, owner)
    })
    .await;
    h.shutdown().await;
}

/// The engine refuses an offer, then a `ready` for the held call comes
/// before the resync asked for: the resync still tells the engine signals
/// were lost.
#[tokio::test(start_paused = true)]
async fn a_ready_before_the_asked_resync_keeps_it_lossy() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    server.inject_to(A, &peer_state(2));
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    until("the announce reached the engine", || {
        engine.directives().iter().any(|d| {
            matches!(
                d,
                VoiceDirective::Signal {
                    event: VoiceInboundEvent::Announce(_),
                    ..
                }
            )
        })
    })
    .await;
    let voice = h.voice();
    engine.set_busy(true);
    voice.on_signal(
        sid,
        VoiceSignal::Offer(
            serde_json::from_value(json!({
                "from_user_id": 2, "encrypted_key": "ZW5j", "iv": "aXY=",
            }))
            .unwrap(),
        ),
    );
    engine.set_busy(false);
    let roster: Vec<VoiceStateRow> = serde_json::from_value(json!([
        {"channel_id": 10, "user_id": 7, "username": "me"},
        {"channel_id": 10, "user_id": 2, "username": "b"},
    ]))
    .unwrap();
    voice.on_signal(
        sid,
        VoiceSignal::Ready {
            me: uid(7),
            roster,
            after_restart: false,
            complete: true,
            away: Duration::ZERO,
        },
    );
    until("the asked resync is lossy", || {
        lossy_resync_with_key(&engine, owner)
    })
    .await;
    h.shutdown().await;
}

/// Two first loads racing (a sign-out and back in before the first load
/// landed) end with one key: the one the keychain keeps.
#[tokio::test]
async fn racing_first_loads_agree_on_one_identity_key() {
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    let (a, b) = tokio::join!(
        load_identity(&keychain, uid(7), HOST),
        load_identity(&keychain, uid(7), HOST)
    );
    let stored = keychain
        .get(&entry(AccountKind::Identity))
        .await
        .unwrap()
        .expect("an identity key in the keychain");
    let stored = owncord_crypto::IdentityKey::from_pkcs8_text(stored.expose_secret())
        .unwrap()
        .public()
        .to_base64();
    assert_eq!(a.unwrap().public, stored);
    assert_eq!(b.unwrap().public, stored);
}

/// With a pin store set, a session with an account gets its call security
/// on its own: the identity key is created in the keychain on first use and
/// reused by the next session, so peers see the same device.
#[tokio::test(start_paused = true)]
async fn the_identity_key_is_created_once_and_reused() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    until("security set", || h.join_voice(sid, ch(10)).is_ok()).await;
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    let stored_key = keychain
        .get(&entry(AccountKind::Identity))
        .await
        .unwrap()
        .expect("an identity key in the keychain");
    let first = load_identity(&keychain, uid(7), HOST).await.unwrap().public;
    assert_eq!(
        owncord_crypto::IdentityKey::from_pkcs8_text(stored_key.expose_secret())
            .unwrap()
            .public()
            .to_base64(),
        first
    );
    let connect_key = engine.directives().into_iter().find_map(|d| match d {
        VoiceDirective::Connect { security, .. } => Some(
            owncord_crypto::IdentityKey::from_pkcs8(security.identity.expose_pkcs8())
                .unwrap()
                .public()
                .to_base64(),
        ),
        _ => None,
    });
    assert_eq!(connect_key.as_deref(), Some(first.as_str()));
    h.shutdown().await;
}

/// A keychain that fails its first reads: the next ones reach the store.
struct LockedAtFirst {
    failures: AtomicUsize,
    store: KeyringBackend,
}

impl SecretBackend for LockedAtFirst {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        let locked = self
            .failures
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
        if locked.is_ok() {
            return Err(PlatformError::Unavailable("locked"));
        }
        self.store.get(account)
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.store.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.store.delete(account)
    }
}

/// A join without a voice key loads it again, and says what the last load
/// ran into.
#[tokio::test(start_paused = true)]
async fn a_join_loads_the_voice_key_again_after_a_locked_keychain() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(LockedAtFirst {
        failures: AtomicUsize::new(1),
        store: KeyringBackend::in_memory().unwrap(),
    }));
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(matches!(
        h.join_voice(sid, ch(10)),
        Err(ClientError::VoiceKey(IdentityError::Keychain))
    ));
    until("security set", || h.join_voice(sid, ch(10)).is_ok()).await;
    h.shutdown().await;
}

/// Waits until the read of the identity key ended. It runs in real time,
/// which the paused clock does not wait for (G-884).
async fn key_read(h: &ClientHandle, sid: SessionId) {
    until("the key read", || {
        !matches!(h.join_voice(sid, ch(10)), Err(ClientError::VoiceNotReady))
    })
    .await;
}

/// A keychain entry that does not parse is never replaced: voice stays off
/// (joins refused) and the entry is unchanged.
#[tokio::test(start_paused = true)]
async fn an_unreadable_identity_key_keeps_voice_off_and_the_entry() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    h.set_peer_pins(PeerPinStore::in_memory());
    let keychain = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
    keychain
        .set(
            &entry(AccountKind::Identity),
            SecretString::from("not-a-key"),
        )
        .await
        .unwrap();
    let mut p = params(&server, A);
    p.account = Some(account(&keychain));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    key_read(&h, sid).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for _ in 0..2 {
        assert!(matches!(
            h.join_voice(sid, ch(10)),
            Err(ClientError::VoiceKey(IdentityError::Unreadable))
        ));
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    assert_eq!(
        keychain
            .get(&entry(AccountKind::Identity))
            .await
            .unwrap()
            .unwrap()
            .expose_secret(),
        "not-a-key"
    );
    h.shutdown().await;
}

/// Each token asks core for a voice resync, so the roster records the
/// user's own row whichever of the token and the row came first.
#[tokio::test(start_paused = true)]
async fn every_token_asks_for_a_voice_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let owners = connect_owners(&engine);
    assert_eq!(owners.len(), 2);
    until("a resync per call", || {
        owners.iter().all(|owner| {
            engine.directives().iter().any(|d| {
                matches!(d, VoiceDirective::Signal { owner: o, event: VoiceInboundEvent::Resync { .. } }
                    if o == owner)
            })
        })
    })
    .await;
    assert!(h.voice().counters().resyncs_asked.load(Ordering::SeqCst) >= 2);
    h.shutdown().await;
}

/// A key not seen before is told once per key. Confirming the one the user
/// was shown has the call check it again; the key in the call is never
/// forgotten, and what was known about a peer goes when they leave.
#[tokio::test(start_paused = true)]
async fn a_changed_key_is_told_once_and_confirmed_for_the_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let key = || {
        let key = owncord_crypto::IdentityKey::generate().unwrap();
        key.public().to_base64()
    };
    let (old, new) = (key(), key());
    // What the engine does with a second key of someone already known.
    assert_eq!(h.confirm_peer_key(sid, uid(8), &old).await, KeyChange::Done);
    let peer = |trust, key: &str| {
        VoiceOutputKind::Peer(PeerSecurity {
            user: uid(8),
            trust,
            safety_number: Some(Arc::from("0000")),
            key: Some(Arc::from(key)),
        })
    };
    let peer_now = || match &*h.call_status().borrow() {
        CallStatus::Held { media, .. } => media.peers.get(&uid(8)).map(|p| p.trust),
        _ => None,
    };
    for kind in [
        peer(PeerTrust::Verified, &old),
        peer(PeerTrust::NewDevice, &new),
        peer(PeerTrust::Verified, &old),
        peer(PeerTrust::NewDevice, &new),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    }
    until("checked", || peer_now() == Some(PeerTrust::NewDevice)).await;

    assert_eq!(h.confirm_peer_key(sid, uid(8), &new).await, KeyChange::Done);
    let rechecks = engine.directives().into_iter().filter(
        |d| matches!(d, VoiceDirective::PinsChanged { owner: o, user } if *o == owner && *user == uid(8)),
    );
    assert_eq!(rechecks.count(), 2, "one per confirmed key");
    assert_eq!(h.forget_peer_key(sid, uid(8), &new).await, KeyChange::Kept);
    assert_eq!(h.forget_peer_key(sid, uid(8), &old).await, KeyChange::Done);
    let checked_again = |d: &VoiceDirective| matches!(d, VoiceDirective::PinsChanged { .. });
    let rechecks = engine.directives().into_iter().filter(checked_again);
    assert_eq!(rechecks.count(), 3, "and one for the forgotten key");
    let kept = h.trusted_keys(sid, uid(8)).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].confirmed && *kept[0].key == *new);

    h.voice().on_signal(
        sid,
        VoiceSignal::Left {
            channel: ch(10),
            user: uid(8),
        },
    );
    assert_eq!(peer_now(), None);
    // Edge case: what the engine still had to say about them comes behind
    // the leave; its own word that they left clears it.
    for (kind, known) in [
        (peer(PeerTrust::Verified, &new), Some(PeerTrust::Verified)),
        (VoiceOutputKind::PeerGone(uid(8)), None),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
        until("taken over", || peer_now() == known).await;
    }
    let CallStatus::Held { media, .. } = h.call_status().borrow().clone() else {
        panic!("held")
    };
    assert!(media.own_safety.is_some());
    let changed = VoiceNotice::PeerKeyChanged {
        session: sid,
        user: uid(8),
    };
    assert_eq!(notices(&h), [changed]);
    h.shutdown().await;
}

/// A key that is not trusted is told once the call is there, and once per key;
/// who does not decrypt is forgotten when the connection goes.
#[tokio::test(start_paused = true)]
async fn a_blocked_key_is_told_once_the_call_is_there() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let peer = PeerSecurity {
        user: uid(8),
        trust: PeerTrust::Blocked,
        safety_number: Some(Arc::from("0000")),
        key: Some(Arc::from("SIX")),
    };
    let media = || match &*h.call_status().borrow() {
        CallStatus::Held { media, .. } => media.clone(),
        _ => panic!("held"),
    };
    let emit = |kind| engine.emit(VoiceOutput { owner, kind });
    let connected = || VoiceOutputKind::State(EngineState::Connected { secured: true });
    let mut told = h.take_voice_notices().expect("taken once");

    let connecting = VoiceOutputKind::State(EngineState::Connecting);
    emit(connecting).await.unwrap();
    emit(VoiceOutputKind::WaitsFor(Some(uid(8)))).await.unwrap();
    emit(VoiceOutputKind::Peer(peer.clone())).await.unwrap();
    until("known", || media().peers.contains_key(&uid(8))).await;
    assert_eq!(media().waits_for, Some(uid(8)));
    assert!(told.try_recv().is_err(), "the join may end by it");

    emit(connected()).await.unwrap();
    let here = [uid(8)];
    let silent = VoiceOutputKind::NotDecrypted(Arc::from(here));
    emit(silent.clone()).await.unwrap();
    until("silent", || *media().not_decrypted == here).await;
    let blocked = VoiceNotice::PeerBlocked {
        session: sid,
        peer: peer.clone(),
    };
    assert_eq!(told.try_recv().unwrap(), blocked);

    let lost = VoiceOutputKind::State(EngineState::Reconnecting);
    emit(lost).await.unwrap();
    until("cleared", || media().not_decrypted.is_empty()).await;
    // Edge case: one that was on its way when the connection went.
    emit(silent).await.unwrap();
    emit(VoiceOutputKind::Peer(peer.clone())).await.unwrap();
    emit(connected()).await.unwrap();
    until("back", || {
        matches!(media().state, Some(EngineState::Connected { .. }))
    })
    .await;
    assert!(media().not_decrypted.is_empty());
    assert!(told.try_recv().is_err(), "told once");

    // A call that ends by such a key says so.
    let error = VoiceError::HolderRefused(peer);
    emit(VoiceOutputKind::Error(error.clone())).await.unwrap();
    let ended = EngineState::Disconnected(DisconnectReason::ConnectionLost);
    emit(VoiceOutputKind::State(ended)).await.unwrap();
    until("ended", || h.ownership(sid) == CallOwnership::None).await;
    let failed = VoiceNotice::Failed {
        session: sid,
        channel: ch(10),
        error,
        was_connected: true,
    };
    assert_eq!(told.try_recv().unwrap(), failed);
    h.shutdown().await;
}

/// A key that could not be written still counts for this run, and the user
/// hears that it was not saved.
#[tokio::test]
async fn a_confirmed_key_that_cannot_be_written_is_reported() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    let (writer, task) = owncord_persist::PersistWriter::spawn();
    let path = std::env::temp_dir().join(format!("oc-trust-{}.json", std::process::id()));
    let store = PeerPinStore::open(path, writer.clone());
    writer.stop().await.unwrap();
    task.await.unwrap();
    h.set_peer_pins(store.clone());
    let security = CallSecurity {
        pins: store.book("a.example"),
        ..test_security(uid(7))
    };
    h.set_voice_security(sid, security).unwrap();
    let key = owncord_crypto::IdentityKey::generate().unwrap();
    let key = key.public().to_base64();
    assert_eq!(
        h.confirm_peer_key(sid, uid(8), &key).await,
        KeyChange::NotSaved
    );
    assert_eq!(h.trusted_keys(sid, uid(8)).map(|k| k.len()), Some(1));
    h.shutdown().await;
}
