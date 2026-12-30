//! What the user is told about a call: a refused join, a kick, trouble with
//! a device.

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
    A, ch, connected, disconnected, held, notices, params, refused, server, start, uid, until,
};
use owncord_proto::payloads::CallEnd;
use std::sync::Arc;
use std::time::Duration;

use owncord_client::{CallMedia, CallStatus, ClientTimings, VoiceNotice};
use owncord_core::VoiceSignal;
use owncord_proto::WsErrorCode;
use owncord_voice_api::{
    CallOwnership, DeviceKind, DeviceReport, DeviceStatus, DisconnectReason, EngineState,
    JoinAttempt, VoiceError, VoiceOutput, VoiceOutputKind, VoiceOwner, test_security,
};

/// A refused join tells the user why, once; the answer to a join this
/// client no longer waits for says nothing.
#[tokio::test(start_paused = true)]
async fn a_refused_join_is_told_with_its_reason() {
    let server = server();
    server.script(|s| s.hold_voice_tokens = true);
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let old = h.join_voice(sid, ch(10)).unwrap();
    let new = h.join_voice(sid, ch(11)).unwrap();
    for request in [old, new, new] {
        h.voice().on_signal(
            sid,
            VoiceSignal::JoinFailed {
                request,
                code: Some(WsErrorCode::ChannelFull),
                sent: true,
                retry_after: None,
            },
        );
    }
    assert_eq!(*h.call_status().borrow(), CallStatus::Idle);
    assert_eq!(
        notices(&h),
        [refused(sid, 11, Some(WsErrorCode::ChannelFull))]
    );
    h.shutdown().await;
}

/// A kick (the `voice_leave` broadcast, then `voice_disconnected`) is told
/// once; one that comes late, about a channel left since, neither ends the
/// new call nor is told.
#[tokio::test(start_paused = true)]
async fn a_kick_is_told_once_and_a_late_one_keeps_the_new_call() {
    let server = server();
    let (client, _engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let voice = h.voice();
    let kick = |channel| VoiceSignal::Disconnected {
        channel: Some(ch(channel)),
        end: CallEnd::Moderator,
    };
    voice.on_signal(sid, kick(12));
    assert!(matches!(h.ownership(sid), CallOwnership::HeldHere(_)));
    voice.on_signal(
        sid,
        VoiceSignal::Left {
            channel: ch(10),
            user: uid(7),
        },
    );
    voice.on_signal(sid, kick(10));
    voice.on_signal(sid, kick(10));
    assert_eq!(h.ownership(sid), CallOwnership::None);
    assert_eq!(notices(&h), [disconnected(sid, 10, CallEnd::Moderator)]);
    h.shutdown().await;
}

/// What the engine says about devices reaches the user, for the held call
/// only, and that it works again.
#[tokio::test(start_paused = true)]
async fn device_trouble_of_the_held_call_is_told() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = held(&server, &h).await;
    let CallOwnership::HeldHere(owner) = h.ownership(sid) else {
        panic!("held")
    };
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(999),
        ..owner
    };
    let device = |status| {
        VoiceOutputKind::Device(DeviceReport {
            kind: DeviceKind::AudioInput,
            status,
        })
    };
    for (owner, kind) in [
        (stale, device(DeviceStatus::Failed)),
        (owner, device(DeviceStatus::Missing)),
        (owner, device(DeviceStatus::Working)),
        (owner, VoiceOutputKind::Error(VoiceError::Microphone)),
    ] {
        engine.emit(VoiceOutput { owner, kind }).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        notices(&h),
        [
            VoiceNotice::Device(DeviceReport {
                kind: DeviceKind::AudioInput,
                status: DeviceStatus::Missing,
            }),
            VoiceNotice::Device(DeviceReport {
                kind: DeviceKind::AudioInput,
                status: DeviceStatus::Working,
            }),
            VoiceNotice::MicrophoneNotSent,
        ]
    );
    h.shutdown().await;
}

/// The call status follows a join from the click to the engine's states
/// and errors, for the held call only.
#[tokio::test(start_paused = true)]
async fn the_call_status_follows_the_join_and_the_engine() {
    let server = server();
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let sid = h.connect(params(&server, A)).await.unwrap();
    connected(&h, sid).await;
    h.set_voice_security(sid, test_security(uid(7))).unwrap();
    let status = h.call_status();
    server.script(|s| s.hold_voice_tokens = true);
    h.join_voice(sid, ch(10)).unwrap();
    assert_eq!(
        *status.borrow(),
        CallStatus::Joining {
            session: sid,
            channel: ch(10),
            moved: false,
            resumes: Default::default(),
        },
        "from the click"
    );
    until("joined on the server", || {
        server.call_of_token(A) == Some(10)
    })
    .await;
    server.release_voice_tokens();
    until("held", || {
        matches!(&*status.borrow(), CallStatus::Held { .. })
    })
    .await;
    let CallStatus::Held { owner, media, .. } = status.borrow().clone() else {
        panic!("held")
    };
    assert_eq!(media, CallMedia::default(), "nothing reported yet");
    let out = |kind| VoiceOutput { owner, kind };
    engine
        .emit(out(VoiceOutputKind::State(EngineState::Connected {
            secured: true,
        })))
        .await
        .unwrap();
    engine
        .emit(out(VoiceOutputKind::Speaking(Arc::from([uid(2), uid(7)]))))
        .await
        .unwrap();
    until(
        "speaking",
        || matches!(&*status.borrow(), CallStatus::Held { media, .. } if media.speaking[..] == [uid(2), uid(7)]),
    )
    .await;
    assert!(
        matches!(&*status.borrow(), CallStatus::Held { media, .. } if media.own_speaking),
        "7 is this user"
    );
    // An output of another call changes nothing.
    let stale = VoiceOwner {
        join_attempt: JoinAttempt(999),
        ..owner
    };
    engine
        .emit(VoiceOutput {
            owner: stale,
            kind: VoiceOutputKind::Error(VoiceError::HeldElsewhere),
        })
        .await
        .unwrap();
    engine
        .emit(out(VoiceOutputKind::Error(VoiceError::Connect)))
        .await
        .unwrap();
    until("the error shows", || {
        matches!(&*status.borrow(), CallStatus::Held { media, .. }
            if media.was_connected && media.error == Some(VoiceError::Connect))
    })
    .await;
    // The engine gives up: the call is over, and the notice says why.
    engine
        .emit(out(VoiceOutputKind::State(EngineState::Disconnected(
            DisconnectReason::ConnectionLost,
        ))))
        .await
        .unwrap();
    until("idle", || *status.borrow() == CallStatus::Idle).await;
    let failed = VoiceNotice::Failed {
        session: sid,
        channel: ch(10),
        error: VoiceError::Connect,
        was_connected: true,
    };
    assert_eq!(notices(&h), [failed]);
    h.shutdown().await;
}
