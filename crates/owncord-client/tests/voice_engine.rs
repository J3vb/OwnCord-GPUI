//! App voice wiring (D-59): what the client hands the voice engine, and
//! what it keeps and hands over later when the engine refuses or is closing.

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
    A, ch, connect_owners, connected, connects, controls_of, fill_commands, held, params,
    peer_state, server, speak, start, uid, until,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use owncord_client::{Client, ClientError, ClientTimings};
use owncord_core::VoiceSignal;
use owncord_proto::SessionId;
use owncord_voice_api::{
    CallOwnership, DeviceInfo, DisconnectReason, EngineBusy, FakeVoiceEngine, VoiceDirective,
    VoiceEngine, VoiceInboundEvent, VoiceOwner, output_channel, test_security,
};
use secrecy::SecretString;
use serde_json::json;

/// The user leaves while the engine is full: the `Disconnect` it refused
/// reaches it once it has room, with nothing handed over before it.
#[tokio::test(start_paused = true)]
async fn a_refused_disconnect_reaches_the_engine_later() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    h.leave_voice(sid);
    tokio::time::sleep(Duration::from_secs(3)).await;
    engine.set_busy(false);
    until("the disconnect", || {
        engine.directives().iter().any(|d| {
            matches!(d, VoiceDirective::Disconnect { owner: o, reason: DisconnectReason::UserLeft }
                if *o == owner)
        })
    })
    .await;
    assert!(
        matches!(
            engine.directives().first(),
            Some(VoiceDirective::Disconnect { .. })
        ),
        "the kept directive goes first"
    );
    h.shutdown().await;
}

fn position(engine: &FakeVoiceEngine, f: impl Fn(&VoiceDirective) -> bool) -> Option<usize> {
    engine.directives().iter().position(f)
}

/// The engine is full across a leave, a join and its token, with signals
/// for the new call: once it has room it gets the old call's
/// `Disconnect`, the new call's `Connect`, then a resync of the new call,
/// in that order.
#[tokio::test(start_paused = true)]
async fn kept_directives_reach_the_engine_in_order_before_the_resync() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(o1) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let CallOwnership::HeldHere(o2) = h.ownership(sid) else {
        panic!("held")
    };
    let mut state = peer_state(2);
    state = state.replace("\"channel_id\":10", "\"channel_id\":11");
    server.inject_to(A, &state);
    server.inject_to(
        A,
        &json!({"type": "voice_e2ee_announce", "payload": {
            "user_id": 2, "public_key": "a2V5", "signature": "c2ln",
        }})
        .to_string(),
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        engine.directives().is_empty(),
        "the busy engine took nothing"
    );
    engine.set_busy(false);
    until("a resync of the new call", || {
        position(&engine, |d| {
            matches!(d, VoiceDirective::Signal { owner, event: VoiceInboundEvent::Resync { .. } }
                if *owner == o2)
        })
        .is_some()
    })
    .await;
    let disconnect = position(
        &engine,
        |d| matches!(d, VoiceDirective::Disconnect { owner, .. } if *owner == o1),
    );
    let connect = position(
        &engine,
        |d| matches!(d, VoiceDirective::Connect { owner, .. } if *owner == o2),
    );
    let resync = position(&engine, |d| {
        matches!(d, VoiceDirective::Signal { owner, event: VoiceInboundEvent::Resync { .. } }
            if *owner == o2)
    });
    assert_eq!(disconnect, Some(0), "{:?}", engine.directives());
    assert_eq!(connect, Some(1), "{:?}", engine.directives());
    assert!(resync > connect);
    h.shutdown().await;
}

/// Kept directives stay bounded: a second `Resumed` of the call replaces
/// the kept one, and a `Disconnect` of a call whose `Connect` is still
/// kept drops both.
#[tokio::test(start_paused = true)]
async fn kept_directives_collapse_per_call() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let _ = engine.take_directives();
    engine.set_busy(true);
    for _ in 0..3 {
        voice.on_signal(
            sid,
            VoiceSignal::Resumed {
                me: uid(7),
                after_restart: false,
                away: Duration::ZERO,
            },
        );
    }
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let resumed = engine
        .take_directives()
        .iter()
        .filter(|d| matches!(d, VoiceDirective::Resumed { .. }))
        .count();
    assert_eq!(resumed, 1);

    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(11)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(11)
    })
    .await;
    let _ = engine.take_directives();
    engine.set_busy(true);
    server.release_voice_tokens();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    h.leave_voice(sid);
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let d = engine.directives();
    assert!(
        !d.iter().any(|d| matches!(
            d,
            VoiceDirective::Connect { .. } | VoiceDirective::Disconnect { .. }
        )),
        "{d:?}"
    );
    h.shutdown().await;
}

/// An engine whose close takes a while and that has room again once it
/// began: it counts directives handed to it after that.
struct SlowClose {
    fake: Arc<FakeVoiceEngine>,
    closing: AtomicBool,
    late: AtomicUsize,
}

impl VoiceEngine for SlowClose {
    fn submit(&self, d: VoiceDirective) -> Result<(), EngineBusy> {
        if self.closing.load(Ordering::SeqCst) {
            self.late.fetch_add(1, Ordering::SeqCst);
        }
        self.fake.submit(d)
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.fake.devices()
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.closing.store(true, Ordering::SeqCst);
        self.fake.set_busy(false);
        Box::pin(tokio::time::sleep(Duration::from_millis(900)))
    }
}

/// Shutdown while the engine is full and a directive is kept for it:
/// nothing is handed to the engine once its close has begun.
#[tokio::test(start_paused = true)]
async fn nothing_reaches_the_engine_after_its_close_began() {
    let server = server();
    let (tx, rx) = output_channel();
    let fake = Arc::new(FakeVoiceEngine::new(tx));
    let engine = Arc::new(SlowClose {
        fake: Arc::clone(&fake),
        closing: AtomicBool::new(false),
        late: AtomicUsize::new(0),
    });
    let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
    let h = client.handle();
    let sid = held(&server, &h).await;
    fake.set_busy(true);
    // The old call's Disconnect and the new call's Connect are kept.
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let _ = h.shutdown().await;
    assert_eq!(engine.late.load(Ordering::SeqCst), 0);
}

/// The call is made while the session's command queue is full: the frames
/// the engine sends for it still reach the server, as a call frame needs
/// no other command before it.
#[tokio::test(start_paused = true)]
async fn a_call_made_on_a_full_command_queue_still_sends_its_frames() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    server.script(|s| s.hold_voice_tokens = true);
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let request = h.join_voice(sid, ch(10)).unwrap();
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    fill_commands(&h, sid);
    h.voice().on_signal(
        sid,
        VoiceSignal::Token {
            channel: ch(10),
            request: Some(request),
            url: "/livekit".to_owned(),
            direct_url: None,
            token: SecretString::from("t"),
            key_holder: false,
        },
    );
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    assert_eq!(connects(&engine), 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    engine.emit(speak(owner)).await.unwrap();
    until("the frame is written", || {
        !server.client_frames_of(A, "voice_speak").is_empty()
    })
    .await;
    h.shutdown().await;
}

/// Every control directive comes after the `Connect` of its call.
fn controls_follow_their_connect(engine: &FakeVoiceEngine) {
    let mut connected = Vec::new();
    for d in engine.directives() {
        match d {
            VoiceDirective::Connect { owner, .. } => connected.push(owner),
            VoiceDirective::SetMuted { owner, .. }
            | VoiceDirective::SetDeafened { owner, .. }
            | VoiceDirective::SetPeerVolumes { owner, .. }
            | VoiceDirective::SetPeerVolume { owner, .. } => {
                assert!(connected.contains(&owner), "a control before its Connect");
            }
            _ => {}
        }
    }
}

/// Edge case (b): the user's mute, deafen and peer volumes reach the engine
/// right after each `Connect` and never before one: set before the first
/// join, they follow its `Connect`; a change while the call is held goes to
/// it at once; when the server restarts mid-call, the rejoin's `Connect`
/// is followed by the state as it is then.
#[tokio::test(start_paused = true)]
async fn the_users_controls_follow_every_connect() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    h.set_voice_muted(true);
    h.set_voice_deafened(true);
    h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(50))
        .unwrap();
    h.set_peer_volume(sid, uid(9), owncord_voice_api::PeerVolume::new(150))
        .unwrap();
    // Back to the default: nothing to send for this peer.
    h.set_peer_volume(sid, uid(9), owncord_voice_api::PeerVolume::DEFAULT)
        .unwrap();
    assert!(engine.directives().is_empty(), "nothing before a call");
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || connects(&engine) == 1).await;
    let first = connect_owners(&engine)[0];
    assert_eq!(
        controls_of(&engine, first),
        ["muted=true", "deafened=true", "volumes 8=50"]
    );
    h.set_voice_muted(false);
    assert_eq!(
        controls_of(&engine, first).last().map(String::as_str),
        Some("muted=false")
    );

    server.restart_notice(2, 1_000);
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.restart_process(0);
    until("rejoined", || connects(&engine) == 2).await;
    let second = connect_owners(&engine)[1];
    assert_ne!(first, second);
    assert_eq!(
        controls_of(&engine, second),
        ["muted=false", "deafened=true", "volumes 8=50"]
    );
    controls_follow_their_connect(&engine);
    assert!(matches!(
        h.set_peer_volume(
            SessionId::new(999).unwrap(),
            uid(8),
            owncord_voice_api::PeerVolume::DEFAULT
        ),
        Err(ClientError::NoSession)
    ));
    h.shutdown().await;
}

/// Controls the engine refused as busy are kept one per kind and call (the
/// latest), handed over in order behind the call's `Connect`.
#[tokio::test(start_paused = true)]
async fn refused_controls_are_kept_once_each_and_in_order() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let owner = connect_owners(&engine)[0];
    let before = controls_of(&engine, owner).len();
    engine.set_busy(true);
    for muted in [true, false, true] {
        h.set_voice_muted(muted);
    }
    for percent in [10, 20, 30] {
        h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(percent))
            .unwrap();
    }
    engine.set_busy(false);
    until("handed over", || controls_of(&engine, owner).len() > before).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        controls_of(&engine, owner)[before..],
        ["muted=true", "volume 8=30"]
    );
    h.shutdown().await;
}

/// An engine that takes a `Connect`, then reports busy until `set_busy`
/// clears it: the controls that follow are kept and handed over later.
struct BusyAfterConnect(Arc<FakeVoiceEngine>);

impl VoiceEngine for BusyAfterConnect {
    fn submit(&self, d: VoiceDirective) -> Result<(), EngineBusy> {
        let connect = matches!(d, VoiceDirective::Connect { .. });
        let taken = self.0.submit(d);
        if connect && taken.is_ok() {
            self.0.set_busy(true);
        }
        taken
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.0.devices()
    }

    fn close(&self) -> Pin<Box<dyn Future<Output = ()> + Send + 'static>> {
        self.0.close()
    }
}

/// Whether an engine that starts each call muted and deafened (D-59) would
/// capture for `owner` after the directives it took: only once it was
/// told both unmuted and undeafened.
fn would_capture(engine: &FakeVoiceEngine, owner: VoiceOwner) -> bool {
    let (mut muted, mut deafened) = (true, true);
    for c in controls_of(engine, owner) {
        match c.as_str() {
            "muted=true" => muted = true,
            "muted=false" => muted = false,
            "deafened=true" => deafened = true,
            "deafened=false" => deafened = false,
            _ => {}
        }
    }
    !muted && !deafened
}

/// The engine takes a call's `Connect` and then refuses the controls that
/// follow: an unmuted user's call captures only once the kept unmute is
/// handed over, and a muted user's call never does.
#[tokio::test(start_paused = true)]
async fn controls_refused_after_connect_keep_the_call_muted_until_handed_over() {
    for user_muted in [false, true] {
        let server = server();
        let (tx, rx) = output_channel();
        let fake = Arc::new(FakeVoiceEngine::new(tx));
        let engine = Arc::new(BusyAfterConnect(Arc::clone(&fake)));
        let client = Client::start(engine, rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        h.set_voice_muted(user_muted);
        let _sid = held(&server, &h).await;
        let owner = connect_owners(&fake)[0];
        assert!(controls_of(&fake, owner).is_empty(), "refused as busy");
        assert!(!would_capture(&fake, owner));
        fake.set_busy(false);
        until("controls handed over", || {
            controls_of(&fake, owner).len() >= 2
        })
        .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(would_capture(&fake, owner), !user_muted);
        controls_follow_their_connect(&fake);
        h.shutdown().await;
    }
}

/// A peer's own ring goes to the engine for the held call. One a busy
/// engine refuses is dropped: no resync is asked for it.
#[tokio::test(start_paused = true)]
async fn a_peers_ring_reaches_the_engine_and_is_never_owed() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let _sid = held(&server, &h).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let asked = || {
        h.voice()
            .counters()
            .resyncs_asked
            .load(std::sync::atomic::Ordering::SeqCst)
    };
    let before = asked();
    let _ = engine.take_directives();
    let rings = || {
        engine
            .directives()
            .into_iter()
            .filter_map(|d| match d {
                VoiceDirective::Signal {
                    event: VoiceInboundEvent::Speaking { user, speaking },
                    ..
                } => Some((user.get(), speaking)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let ring = |speaking: serde_json::Value| {
        server.inject(
            &json!({"type": "voice_speaking", "payload": {"user_id": 2, "speaking": speaking}})
                .to_string(),
        );
    };
    ring(json!(true));
    ring(json!(null));
    until("both rings", || rings().len() == 2).await;
    assert_eq!(rings(), [(2, Some(true)), (2, None)]);
    engine.set_busy(true);
    ring(json!(true));
    tokio::time::sleep(Duration::from_secs(5)).await;
    engine.set_busy(false);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(rings().len(), 2, "dropped");
    assert_eq!(asked(), before);
    h.shutdown().await;
}

/// A `Disconnect` kept for a busy engine drops the kept controls of its own
/// call only: after a leave and a join while the engine is full, it gets
/// the old call's `Disconnect`, then the new call's `Connect` and controls,
/// in that order, and none of the old call's controls.
#[tokio::test(start_paused = true)]
async fn a_kept_disconnect_drops_only_its_own_calls_controls() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(a) = h.ownership(sid) else {
        panic!("held")
    };
    let _ = engine.take_directives();
    engine.set_busy(true);
    // Kept for call A, then dropped by A's Disconnect.
    h.set_voice_muted(true);
    h.set_peer_volume(sid, uid(8), owncord_voice_api::PeerVolume::new(40))
        .unwrap();
    h.join_voice(sid, ch(11)).unwrap();
    until(
        "held in 11",
        || matches!(h.ownership(sid), CallOwnership::HeldHere(o) if o.channel == ch(11)),
    )
    .await;
    let CallOwnership::HeldHere(b) = h.ownership(sid) else {
        panic!("held")
    };
    assert!(
        engine.directives().is_empty(),
        "the busy engine took nothing"
    );
    engine.set_busy(false);
    until("B's controls", || controls_of(&engine, b).len() >= 3).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let d = engine.directives();
    assert!(
        matches!(&d[0], VoiceDirective::Disconnect { owner, .. } if *owner == a),
        "{d:?}"
    );
    assert!(
        matches!(&d[1], VoiceDirective::Connect { owner, .. } if *owner == b),
        "{d:?}"
    );
    assert!(controls_of(&engine, a).is_empty(), "{d:?}");
    assert_eq!(
        controls_of(&engine, b),
        ["muted=true", "deafened=false", "volumes 8=40"]
    );
    let calls = d
        .iter()
        .filter(|d| !matches!(d, VoiceDirective::Signal { .. }))
        .count();
    assert_eq!(calls, 5, "{d:?}");
    h.shutdown().await;
}
