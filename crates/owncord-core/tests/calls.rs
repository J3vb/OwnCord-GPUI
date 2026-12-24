//! DM calls, voice moderation and voice channel sessions through a session
//! against the fake server.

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

use std::sync::Arc;
use std::time::Duration;

use owncord_core::actions::ActionOutcome;
use owncord_core::presence::PresenceChange;
use owncord_core::{
    AlertSink, CallAction, CallsView, ConnectionState, DeltaView, RingPhase, SessionCommand,
    new_request_id,
};
use owncord_proto::payloads::{UserStatus, VoiceStateRow};
use owncord_proto::{UserId, WsErrorCode};
use owncord_testserver::{FakeServer, MemConnector, VirtualDevice};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::Instant;

use common::{Collect, Harness, ME, NOW, TOKEN, ch, panes};

const ALICE: i64 = 2;
const BOB: i64 = 3;
const VOICE: i64 = 10;

fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// A connected session of one of the two sides of a call.
trait CallsHarness {
    async fn connected(server: &FakeServer) -> Self;
    /// `voice_room`: how many voice signals can wait for the orchestrator.
    async fn with_voice_room(server: &FakeServer, voice_room: usize) -> Self;
    async fn online(&mut self);
    fn look(&mut self) -> &DeltaView;
    fn calls(&mut self) -> Arc<CallsView>;
    fn phase(&mut self) -> Option<RingPhase>;
    fn voice_row(&mut self, user: i64) -> Option<VoiceStateRow>;
    fn act(&self, action: CallAction) -> oneshot::Receiver<ActionOutcome>;
    async fn sit(&mut self, channel: i64);
    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool);
}

impl CallsHarness for Harness {
    async fn connected(server: &FakeServer) -> Self {
        Self::with_voice_room(server, 64).await
    }

    async fn with_voice_room(server: &FakeServer, voice_room: usize) -> Self {
        server.add_account(TOKEN, ME, "me");
        let conn = MemConnector::new(server.clone());
        let alerts = Arc::new(Collect::default());
        let mut h = Harness::spawn(server.clone(), panes(), voice_room, |p| {
            p.connector = Arc::new(conn.clone());
            p.dms = server.dms_for(ME);
            p.alerts = Some(alerts.clone() as Arc<dyn AlertSink>);
        });
        h.conn = Some(conn);
        h.alerts = alerts;
        h.online().await;
        h
    }

    async fn online(&mut self) {
        self.until("connected", |h| h.is_connected()).await;
    }

    fn look(&mut self) -> &DeltaView {
        let groups = self.acc.take_all();
        self.view.apply_all(groups.iter());
        &self.view
    }

    fn calls(&mut self) -> Arc<CallsView> {
        Arc::clone(&self.look().calls)
    }

    /// The phase of the user's own ring.
    fn phase(&mut self) -> Option<RingPhase> {
        self.calls().outgoing.as_ref().map(|o| o.phase)
    }

    fn voice_row(&mut self, user: i64) -> Option<VoiceStateRow> {
        self.look()
            .voice
            .iter()
            .find(|v| v.user_id == uid(user))
            .cloned()
    }

    fn act(&self, action: CallAction) -> oneshot::Receiver<ActionOutcome> {
        let (reply, rx) = oneshot::channel();
        self.handle
            .command(SessionCommand::CallAct {
                request: new_request_id(),
                action,
                reply,
            })
            .unwrap();
        rx
    }

    /// Takes a seat in `channel`, as the voice orchestrator would.
    async fn sit(&mut self, channel: i64) {
        self.handle
            .command(SessionCommand::VoiceJoin {
                request: new_request_id(),
                channel: ch(channel),
                user_initiated: true,
                password: None,
            })
            .unwrap();
        self.until("own seat", |h| {
            h.voice_row(ME).is_some_and(|v| v.channel_id == ch(channel))
        })
        .await;
    }

    async fn until(&mut self, what: &str, f: impl FnMut(&mut Self) -> bool) {
        self.wait(what, Duration::from_secs(60), f).await;
    }
}

fn device(server: &FakeServer, token: &str, user: i64, name: &str) -> VirtualDevice {
    server.add_account(token, user, name);
    let d = server.virtual_device(token);
    d.send(
        "auth",
        json!({"token": token, "epoch": owncord_proto::PROTOCOL_EPOCH}),
    );
    d
}

fn kinds(d: &mut VirtualDevice, kind: &str) -> Vec<Value> {
    d.received()
        .into_iter()
        .filter(|f| f["type"] == kind)
        .collect()
}

/// Puts `user` in the member list, shown online or offline.
fn member(server: &FakeServer, user: i64, status: &str) {
    let who = json!({"id": user, "username": format!("user{user}"), "avatar": null,
        "role": "member"});
    server.broadcast("member_join", json!({"user": who, "status": status}));
}

#[tokio::test(start_paused = true)]
async fn a_ring_goes_out_waits_and_ends_when_the_other_person_joins() {
    let server = FakeServer::new();
    let mut alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    member(&server, ALICE, "online");

    // Not in the call yet: nothing is sent.
    assert_eq!(
        h.act(CallAction::Ring { channel: ch(dm) }).await,
        Ok(ActionOutcome::NotSent)
    );
    h.sit(dm).await;
    h.until("presence", |h| h.look().presence.contains_key(&uid(ALICE)))
        .await;
    let ring = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("ringing", |h| {
        matches!(h.phase(), Some(RingPhase::Ringing { .. }))
    })
    .await;
    assert_eq!(kinds(&mut alice, "call_incoming").len(), 1);
    assert_eq!(
        h.calls().outgoing.as_ref().unwrap().pending[..],
        [uid(ALICE)]
    );

    alice.send("voice_join", json!({"channel_id": dm}));
    h.until("answered", |h| {
        let c = h.calls();
        c.outgoing.is_none() && c.answered.is_some_and(|a| !a.alone)
    })
    .await;
    alice.send("voice_leave", json!({}));
    h.until("alone", |h| h.calls().answered.is_some_and(|a| a.alone))
        .await;
    assert_eq!(
        ring.await,
        Ok(ActionOutcome::Done),
        "only a refusal answers"
    );
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_unanswered_ring_ends_after_its_window_and_a_decline_at_once() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    member(&server, ALICE, "online");
    h.sit(dm).await;
    h.until("presence", |h| h.look().presence.contains_key(&uid(ALICE)))
        .await;
    let start = Instant::now();
    let _first = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("no answer", |h| h.phase() == Some(RingPhase::NoAnswer))
        .await;
    assert!(start.elapsed() >= Duration::from_secs(30));

    let _second = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("ringing again", |h| {
        matches!(h.phase(), Some(RingPhase::Ringing { .. }))
    })
    .await;
    alice.send("call_decline", json!({"channel_id": dm}));
    h.until("declined", |h| h.phase() == Some(RingPhase::Declined))
        .await;

    // Shown offline: told at once, and the ring still goes out.
    server.broadcast("presence", json!({"user_id": ALICE, "status": "offline"}));
    h.until("offline shown", |h| {
        h.look()
            .presence
            .get(&uid(ALICE))
            .is_some_and(|p| p.status == UserStatus::Offline)
    })
    .await;
    let sent = server.client_frames("call_ring").len();
    let _third = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("offline", |h| h.phase() == Some(RingPhase::Offline))
        .await;
    assert_eq!(server.client_frames("call_ring").len(), sent + 1);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_group_ring_waits_for_the_people_online_and_the_last_decline_ends_it() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let bob = device(&server, "bob", BOB, "bob");
    let group = server.add_group(ME, &[ME, ALICE, BOB, 4], "g");
    let mut h = Harness::connected(&server).await;
    member(&server, 4, "offline");
    member(&server, ALICE, "online");
    member(&server, BOB, "online");
    h.sit(group).await;
    h.until("presence", |h| h.look().presence.contains_key(&uid(BOB)))
        .await;
    let _ring = h.act(CallAction::Ring { channel: ch(group) });
    h.until("two pending", |h| {
        h.calls()
            .outgoing
            .as_ref()
            .is_some_and(|o| o.pending.len() == 2)
    })
    .await;
    alice.send("call_decline", json!({"channel_id": group}));
    h.until("one pending", |h| {
        h.calls()
            .outgoing
            .as_ref()
            .is_some_and(|o| o.pending[..] == [uid(BOB)])
    })
    .await;
    assert!(matches!(h.phase(), Some(RingPhase::Ringing { .. })));
    bob.send("call_decline", json!({"channel_id": group}));
    h.until("declined", |h| h.phase() == Some(RingPhase::Declined))
        .await;
    h.finish().await;
}

/// Edge case: the socket drops while a second ring is held back for the
/// server's limit. It is never sent after the reconnect.
#[tokio::test(start_paused = true)]
async fn a_held_back_ring_is_spaced_and_dropped_with_the_connection() {
    let server = FakeServer::new();
    let mut alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    h.sit(dm).await;
    let _first = h.act(CallAction::Ring { channel: ch(dm) });
    let start = Instant::now();
    let _second = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("second ring", |h| {
        h.server.client_frames("call_ring").len() == 2
    })
    .await;
    assert!(start.elapsed() >= Duration::from_secs(3));
    assert_eq!(kinds(&mut alice, "call_incoming").len(), 2, "none refused");

    // Given up while it is held back: it does not go out.
    drop(h.act(CallAction::Ring { channel: ch(dm) }));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(server.client_frames("call_ring").len(), 2);

    let _now = h.act(CallAction::Ring { channel: ch(dm) });
    let third = h.act(CallAction::Ring { channel: ch(dm) });
    tokio::time::sleep(Duration::from_millis(100)).await;
    server.cut_token(TOKEN);
    assert_eq!(third.await, Ok(ActionOutcome::NotSent));
    h.online().await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(server.client_frames("call_ring").len(), 3);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_ring_the_server_refuses_until_the_request_is_accepted_marks_the_dm() {
    let server = FakeServer::new();
    server.script(|s| s.refuse_rings = vec![(1_000, "CALL_REQUIRES_ACCEPTANCE")]);
    let alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    assert_eq!(dm, 1_000);
    let mut h = Harness::connected(&server).await;
    h.sit(dm).await;
    assert_eq!(
        h.act(CallAction::Ring { channel: ch(dm) }).await,
        Ok(ActionOutcome::Refused(Some(
            WsErrorCode::CallRequiresAcceptance
        )))
    );
    h.until("marked", |h| {
        let c = h.calls();
        c.outgoing.is_none() && c.waiting[..] == [ch(dm)]
    })
    .await;
    // A message from them says they accepted.
    server.post_dm(dm, ALICE, "hi");
    h.until("mark gone", |h| h.calls().waiting.is_empty()).await;
    drop(alice);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn an_incoming_call_rings_and_is_missed_when_the_caller_leaves() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    alice.send("voice_join", json!({"channel_id": dm}));
    alice.send("call_ring", json!({"channel_id": dm}));
    h.until("ringing", |h| {
        h.calls()
            .incoming
            .as_ref()
            .is_some_and(|c| c.channel == ch(dm) && c.from == uid(ALICE) && &*c.username == "alice")
    })
    .await;
    alice.send("voice_leave", json!({}));
    h.until("missed", |h| h.calls().incoming.is_none()).await;
    assert_eq!(h.alerts.calls(), [(true, dm), (false, dm)]);
    h.finish().await;
}

/// The server holds back the calls of someone blocked in a direct message,
/// not in a group.
#[tokio::test(start_paused = true)]
async fn a_blocked_person_rings_nobody_here() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let bob = device(&server, "bob", BOB, "bob");
    let (dm, other) = (server.add_dm(ALICE, 0), server.add_dm(BOB, 0));
    server.set_blocked(&[uid(ALICE)]);
    let mut h = Harness::connected(&server).await;
    alice.send("voice_join", json!({"channel_id": dm}));
    alice.send("call_ring", json!({"channel_id": dm}));
    bob.send("voice_join", json!({"channel_id": other}));
    bob.send("call_ring", json!({"channel_id": other}));
    h.until("ringing", |h| {
        h.calls()
            .incoming
            .as_ref()
            .is_some_and(|c| c.from == uid(BOB))
    })
    .await;
    assert_eq!(h.alerts.calls(), [(true, other)]);
    h.finish().await;
}

/// Edge case: the user's other device declines; the ring here stops and
/// nothing counts as missed.
#[tokio::test(start_paused = true)]
async fn a_decline_here_tells_the_caller_and_one_elsewhere_stops_the_ring() {
    let server = FakeServer::new();
    let mut alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    let other = device(&server, "device-b", ME, "me");
    let mut rang = 0;
    for here in [true, false] {
        alice.send("voice_join", json!({"channel_id": dm}));
        alice.send("call_ring", json!({"channel_id": dm}));
        h.until("ringing", |h| h.calls().incoming.is_some()).await;
        rang += 1;
        if here {
            assert_eq!(
                h.act(CallAction::Decline { channel: ch(dm) }).await,
                Ok(ActionOutcome::Done)
            );
        } else {
            other.send("call_decline", json!({"channel_id": dm}));
        }
        h.until("stopped", |h| h.calls().incoming.is_none()).await;
        assert_eq!(kinds(&mut alice, "call_declined").len(), 1);
        alice.send("voice_leave", json!({}));
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    assert_eq!(h.alerts.calls(), vec![(true, dm); rang], "none missed");
    h.finish().await;
}

/// Edge case: another server is on screen, so only the call state tells
/// that a call makes no sound here.
#[tokio::test(start_paused = true)]
async fn the_call_state_says_do_not_disturb() {
    let server = FakeServer::new();
    let mut h = Harness::connected(&server).await;
    assert!(!h.calls().dnd);
    for (status, dnd) in [(UserStatus::Dnd, true), (UserStatus::Online, false)] {
        h.handle
            .command(SessionCommand::SetPresence(PresenceChange {
                status: Some(status),
                ..PresenceChange::default()
            }))
            .unwrap();
        h.until("told", |h| h.calls().dnd == dnd).await;
    }
    h.finish().await;
}

/// Edge case: the ring window ends while the connection is down.
#[tokio::test(start_paused = true)]
async fn a_ring_ends_by_its_window_while_the_connection_is_down() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    alice.send("voice_join", json!({"channel_id": dm}));
    alice.send("call_ring", json!({"channel_id": dm}));
    h.until("ringing", |h| h.calls().incoming.is_some()).await;
    h.conn().fail_next_dials(1_000);
    server.cut_token(TOKEN);
    h.until("missed", |h| h.calls().incoming.is_none()).await;
    assert_eq!(h.alerts.calls(), [(true, dm), (false, dm)]);
    h.finish().await;
}

/// Hanging up ends the user's own ring at once, also while the connection is
/// down and no roster comes to say so: no "no answer" follows.
#[tokio::test(start_paused = true)]
async fn hanging_up_ends_the_ring_while_the_connection_is_down() {
    let server = FakeServer::new();
    let _alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    member(&server, ALICE, "online");
    h.sit(dm).await;
    h.until("presence", |h| h.look().presence.contains_key(&uid(ALICE)))
        .await;
    let _ring = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("ringing", |h| h.phase().is_some()).await;
    h.conn().fail_next_dials(1_000);
    server.cut_token(TOKEN);
    h.until("offline", |h| {
        !matches!(
            *h.handle.state().borrow(),
            ConnectionState::Connected { .. }
        )
    })
    .await;
    assert!(matches!(h.phase(), Some(RingPhase::Ringing { .. })));
    let (reply, _left) = oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(h.phase(), None);
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn moderation_is_done_when_the_roster_shows_it_and_a_refusal_is_told() {
    let server = FakeServer::new();
    let mut alice = device(&server, "alice", ALICE, "alice");
    let mut h = Harness::connected(&server).await;
    alice.send("voice_join", json!({"channel_id": VOICE}));
    h.until("seated", |h| h.voice_row(ALICE).is_some()).await;
    let mute = |muted| CallAction::Mute {
        channel: ch(VOICE),
        user: uid(ALICE),
        muted,
    };
    assert_eq!(h.act(mute(true)).await, Ok(ActionOutcome::Done));
    assert!(h.voice_row(ALICE).unwrap().server_muted);
    assert_eq!(h.act(mute(false)).await, Ok(ActionOutcome::Done));
    let deafen = CallAction::Deafen {
        channel: ch(VOICE),
        user: uid(ALICE),
        deafened: true,
    };
    assert_eq!(h.act(deafen).await, Ok(ActionOutcome::Done));
    let row = h.voice_row(ALICE).unwrap();
    assert!(row.server_deafened && row.server_muted);

    server.script(|s| s.refuse_moderation = Some("FORBIDDEN"));
    assert_eq!(
        h.act(mute(false)).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::Forbidden)))
    );
    server.script(|s| s.refuse_moderation = None);
    let to = CallAction::Move {
        user: uid(ALICE),
        to: ch(11),
    };
    // Done once they are in the other channel, not when they left this one.
    let moved = h.act(to.clone());
    h.until("left", |h| h.voice_row(ALICE).is_none()).await;
    assert_eq!(kinds(&mut alice, "voice_moved").len(), 1);
    alice.send("voice_join", json!({"channel_id": 11}));
    assert_eq!(moved.await, Ok(ActionOutcome::Done));
    alice.send("voice_join", json!({"channel_id": VOICE}));
    h.until("back", |h| h.voice_row(ALICE).is_some()).await;
    // Somebody who is reconnecting is taken out, and the move is refused.
    server.script(|s| s.movers_reconnect = true);
    assert_eq!(
        h.act(to).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::VoiceError)))
    );
    alice.send("voice_join", json!({"channel_id": VOICE}));
    h.until("back again", |h| h.voice_row(ALICE).is_some())
        .await;
    assert_eq!(
        h.act(CallAction::Disconnect { user: uid(ALICE) }).await,
        Ok(ActionOutcome::Done)
    );
    assert!(h.voice_row(ALICE).is_none());
    h.finish().await;
}

#[tokio::test(start_paused = true)]
async fn a_voice_channel_keeps_its_start_and_status_until_it_empties() {
    let server = FakeServer::new();
    let started = i64::try_from(NOW).unwrap() - 60_000;
    server.script(|s| s.voice_sessions_from_ms = Some(started));
    let alice = device(&server, "alice", ALICE, "alice");
    alice.send("voice_join", json!({"channel_id": VOICE}));
    let mut h = Harness::connected(&server).await;
    h.until("session from ready", |h| h.look().voice_rooms.len() == 1)
        .await;
    assert!(h.look().voice_rooms[0].started_at_ms.is_some());

    let status = |text: &str| CallAction::Status {
        channel: ch(VOICE),
        status: text.into(),
    };
    assert_eq!(
        h.act(status("not in it")).await,
        Ok(ActionOutcome::Refused(Some(WsErrorCode::VoiceError)))
    );
    h.sit(VOICE).await;
    assert_eq!(
        h.act(status(&"x".repeat(129))).await,
        Ok(ActionOutcome::NotSent)
    );
    assert_eq!(h.act(status("raid at 9")).await, Ok(ActionOutcome::Done));
    let room = h.look().voice_rooms[0].clone();
    assert_eq!(
        (&*room.status, room.status_by),
        ("raid at 9", Some(uid(ME)))
    );

    let (reply, _left) = oneshot::channel();
    h.handle
        .command(SessionCommand::VoiceLeave { reply })
        .unwrap();
    alice.send("voice_leave", json!({}));
    h.until("gone", |h| h.look().voice_rooms.is_empty()).await;
    h.finish().await;
}

/// A session that ended for good hears nothing more of its calls: neither the
/// one that rings here nor the user's own ring goes on.
#[tokio::test(start_paused = true)]
async fn a_ring_ends_with_its_session() {
    for own in [false, true] {
        let server = FakeServer::new();
        let alice = device(&server, "alice", ALICE, "alice");
        let dm = server.add_dm(ALICE, 0);
        let mut h = Harness::connected(&server).await;
        member(&server, ALICE, "online");
        let mut ring = None;
        if own {
            h.sit(dm).await;
            ring = Some(h.act(CallAction::Ring { channel: ch(dm) }));
            h.until("calling", |h| h.phase().is_some()).await;
        } else {
            alice.send("voice_join", json!({"channel_id": dm}));
            alice.send("call_ring", json!({"channel_id": dm}));
            h.until("ringing", |h| h.calls().incoming.is_some()).await;
        }
        let banned = json!({"type": "error", "payload": {"code": "BANNED", "message": "banned"}});
        server.inject_to(TOKEN, &banned.to_string());
        h.until("over", |h| {
            matches!(*h.handle.state().borrow(), ConnectionState::Terminal(_))
        })
        .await;
        h.until("quiet", |h| *h.calls() == CallsView::default())
            .await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        let rang: &[_] = if own { &[] } else { &[(true, dm)] };
        assert_eq!(h.alerts.calls(), rang, "not missed");
        drop(ring);
        h.finish().await;
    }
}

/// The end of a session reaches the call held on it, also when the voice
/// signals before it still fill the queue then.
#[tokio::test(start_paused = true)]
async fn the_end_of_a_session_reaches_a_busy_call() {
    let server = FakeServer::new();
    let mut h = Harness::with_voice_room(&server, 1).await;
    let banned = json!({"type": "error", "payload": {"code": "BANNED", "message": "banned"}});
    server.inject_to(TOKEN, &banned.to_string());
    h.until("over", |h| {
        matches!(*h.handle.state().borrow(), ConnectionState::Terminal(_))
    })
    .await;
    let end = async {
        while let Some(signal) = h.voice.recv().await {
            if matches!(signal, owncord_core::VoiceSignal::SessionOver) {
                return true;
            }
        }
        false
    };
    let told = tokio::time::timeout(Duration::from_secs(5), end).await;
    assert_eq!(told, Ok(true));
    h.finish().await;
}

/// The user goes on with their call on another device: the room still has
/// them, alone, and the calling tone ends here.
#[tokio::test(start_paused = true)]
async fn a_ring_ends_when_another_device_takes_the_call() {
    let server = FakeServer::new();
    let _alice = device(&server, "alice", ALICE, "alice");
    let dm = server.add_dm(ALICE, 0);
    let mut h = Harness::connected(&server).await;
    member(&server, ALICE, "online");
    h.sit(dm).await;
    let ring = h.act(CallAction::Ring { channel: ch(dm) });
    h.until("calling", |h| h.phase().is_some()).await;
    for (channel, over) in [(VOICE, false), (dm, true)] {
        let moved = json!({"channel_id": channel, "reason": "moved_to_other_device"});
        let frame = json!({"type": "voice_disconnected", "payload": moved});
        server.inject_to(TOKEN, &frame.to_string());
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(h.phase().is_none(), over, "{channel}");
    }
    assert!(h.voice_row(ME).is_some_and(|v| v.channel_id == ch(dm)));
    drop(ring);
    h.finish().await;
}

/// The user is taken out of a group while its call rings: the ring ends, and
/// the call was not missed.
#[tokio::test(start_paused = true)]
async fn a_group_that_is_gone_was_not_missed() {
    let server = FakeServer::new();
    let alice = device(&server, "alice", ALICE, "alice");
    let group = server.add_group(ALICE, &[ALICE, ME, BOB], "trio");
    let mut h = Harness::connected(&server).await;
    alice.send("voice_join", json!({"channel_id": group}));
    alice.send("call_ring", json!({"channel_id": group}));
    h.until("ringing", |h| h.calls().incoming.is_some()).await;
    let gone = json!({"type": "dm_channel_close", "payload": {"channel_id": group}});
    server.inject_to(TOKEN, &gone.to_string());
    h.until("quiet", |h| h.calls().incoming.is_none()).await;
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(h.alerts.calls(), [(true, group)]);
    h.finish().await;
}
