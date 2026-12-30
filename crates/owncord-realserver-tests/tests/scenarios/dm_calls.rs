//! Calling somebody in a DM: the client joins, rings once the media is
//! connected, and leaves again when the other person cannot be called yet.

use owncord_client::calls::DmCallOutcome;
use owncord_client::voice::CallStatus;
use owncord_core::{CallAction, RingPhase};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, UserId, WsErrorCode};
use owncord_voice_api::{EngineState, VoiceDirective, VoiceOutput, VoiceOutputKind};

use super::actions::{World, done, request_from, seen};
use crate::harness::{Device, Server, until};

/// Calls `dm` as the app does, with `video` with the camera on; the engine
/// reports its media once it has the call.
async fn call(device: &Device, dm: ChannelId, video: bool) -> DmCallOutcome {
    let h = device.h();
    let media = async {
        let status = h.call_status();
        let held = || matches!(&*status.borrow(), CallStatus::Held { .. });
        until("the call held", held).await;
        let CallStatus::Held { owner, .. } = status.borrow().clone() else {
            panic!("the call ended")
        };
        let connected = EngineState::Connected { secured: true };
        let kind = VoiceOutputKind::State(connected);
        let output = VoiceOutput { owner, kind };
        device.engine.emit(output).await.unwrap();
    };
    let start = async {
        if video {
            h.start_dm_video_call(device.sid(), dm).await
        } else {
            h.start_dm_call(device.sid(), dm).await
        }
    };
    let (outcome, ()) = tokio::join!(start, media);
    outcome.unwrap()
}

/// The camera was turned on in the call of `device`.
async fn camera_on(device: &Device) {
    let on = |d: &VoiceDirective| matches!(d, VoiceDirective::SetCamera { on: true, .. });
    let engine = &device.engine;
    until("the camera", || engine.directives().iter().any(on)).await;
}

async fn idle(device: &Device) {
    let status = device.h().call_status();
    let idle = || matches!(&*status.borrow(), CallStatus::Idle);
    until("out of the call", idle).await;
}

fn in_call(d: &Device, user: UserId, dm: ChannelId) -> bool {
    let mut voice = d.view.voice.iter();
    voice.any(|v| v.user_id == user && v.channel_id == dm)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_dm_call_rings_who_accepted_it() {
    let world = World::on(Server::start_with_voice().await).await;
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, bob_id) = world.device("bob").await;
    // The ring of somebody who shows as offline waits for no answer.
    seen(&mut alice, "bob online", |d| {
        let presence = d.view.presence.get(&bob_id);
        presence.is_some_and(|p| p.status == UserStatus::Online)
    })
    .await;
    let dm = alice.h().open_dm(alice.sid(), bob_id).await.unwrap();
    let ring = |d: &Device| {
        let (h, sid) = (d.h(), d.sid());
        async move { h.ring_dm_call(sid, dm).await.unwrap() }
    };
    assert_eq!(ring(&alice).await, DmCallOutcome::NotRung, "not in it");

    // Bob has not accepted her request: nobody is there, so she leaves.
    alice.send(dm, "can I call?").await;
    let request = request_from(&mut bob, alice_id).await;
    let refused = DmCallOutcome::Refused {
        code: Some(WsErrorCode::CallRequiresAcceptance),
        left: true,
    };
    assert_eq!(call(&alice, dm, false).await, refused);
    idle(&alice).await;
    bob.pump();
    assert!(bob.view.calls.incoming.is_none(), "it did not ring");

    bob.h().accept_dm_request(bob.sid(), request).await.unwrap();
    assert_eq!(call(&alice, dm, false).await, DmCallOutcome::Rang);
    let from_alice = |d: &Device| {
        let incoming = d.view.calls.incoming.as_ref();
        incoming.is_some_and(|c| c.from == alice_id)
    };
    seen(&mut bob, "the call", from_alice).await;
    let decline = CallAction::Decline { channel: dm };
    done(bob.h().call_action(bob.sid(), decline)).await;
    seen(&mut bob, "the call declined", |d| !from_alice(d)).await;
    // Not before she knows: bob is told of his own decline too, which would
    // end a ring that came in between.
    seen(&mut alice, "the decline", |d| {
        let ring = d.view.calls.outgoing.as_ref();
        ring.is_some_and(|r| r.phase == RingPhase::Declined)
    })
    .await;

    assert_eq!(ring(&alice).await, DmCallOutcome::Rang, "once more");
    seen(&mut bob, "the second ring", from_alice).await;
    bob.h().answer_dm_call(bob.sid(), dm).unwrap();
    seen(&mut alice, "bob in the call", |d| in_call(d, bob_id, dm)).await;
    seen(&mut bob, "the ring over", |d| !from_alice(d)).await;

    // The other way round, both with their camera on.
    for device in [&alice, &bob] {
        device.h().leave_voice(device.sid());
        idle(device).await;
    }
    seen(&mut bob, "nobody in the call", |d| d.view.voice.is_empty()).await;
    assert_eq!(call(&bob, dm, true).await, DmCallOutcome::Rang);
    camera_on(&bob).await;
    seen(&mut alice, "bob's ring", |d| {
        d.view
            .calls
            .incoming
            .as_ref()
            .is_some_and(|c| c.from == bob_id)
    })
    .await;
    alice.h().answer_dm_video_call(alice.sid(), dm).unwrap();
    seen(&mut bob, "alice in the call", |d| in_call(d, alice_id, dm)).await;
    camera_on(&alice).await;

    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}
