//! What becomes of a call when the connection to its server goes: how long an
//! absence is joined again, a join whose answer went with it, and a session
//! that is over for good. And what the user is told when the server ends a
//! call. The session reaches the fake server in memory
//! under paused tokio time (G-120).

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

#[path = "voice_drops/cancelled_join.rs"]
mod cancelled_join;
#[path = "voice_drops/lost_call.rs"]
mod lost_call;
#[path = "voice_drops/refused_mute.rs"]
mod refused_mute;

use std::sync::Arc;
use std::time::Duration;

use owncord_client::{CallStatus, Client, ClientHandle, ClientTimings, ConnectParams, VoiceNotice};
use owncord_core::{ConnectionState, SessionConfig, VoiceSignal};
use owncord_proto::payloads::CallEnd;
use owncord_proto::{ChannelId, SessionId, UserId, WsErrorCode};
use owncord_testserver::{FakeServer, ManualClock, MemConnector, VirtualDevice};
use owncord_voice_api::{
    CallOwnership, DisconnectReason, FakeVoiceEngine, VoiceDirective, output_channel, test_security,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use tokio::time::Instant;

const A: &str = "device-a";
const PHONE: &str = "device-b";

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

/// This device, the fake server, and the PC's wall clock.
struct Setup {
    server: FakeServer,
    conn: MemConnector,
    _client: Client,
    h: ClientHandle,
    engine: Arc<FakeVoiceEngine>,
    clock: ManualClock,
    sid: SessionId,
}

impl Setup {
    /// Signed in, in no call.
    async fn new() -> Self {
        let server = FakeServer::new();
        server.add_account(A, 7, "me");
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        let clock = ManualClock::new(1_800_000_000_000);
        let conn = MemConnector::new(server.clone());
        let sid = sign_in(&h, "one", &server, &conn, &clock).await;
        Self {
            server,
            conn,
            _client: client,
            h,
            engine,
            clock,
            sid,
        }
    }

    /// In a call in channel 10.
    async fn held() -> Self {
        let s = Self::new().await;
        s.h.join_voice(s.sid, ch(10)).unwrap();
        until("held", || s.held_in() == Some(ch(10))).await;
        s
    }

    fn held_in(&self) -> Option<ChannelId> {
        match self.h.ownership(self.sid) {
            CallOwnership::HeldHere(o) => Some(o.channel),
            _ => None,
        }
    }

    fn sent(&self, kind: &str) -> usize {
        self.server.client_frames_of(A, kind).len()
    }

    /// How often the engine was told to join a room.
    fn connects(&self) -> usize {
        let connect = |d: &VoiceDirective| matches!(d, VoiceDirective::Connect { .. });
        self.engine
            .directives()
            .iter()
            .filter(|d| connect(d))
            .count()
    }

    fn connected(&self) -> bool {
        let state = self.h.connection_state(self.sid).unwrap();
        let state = state.borrow();
        matches!(*state, ConnectionState::Connected { .. })
    }

    /// Cuts the connection; no dial gets through until
    /// `conn.fail_next_dials(0)`.
    async fn offline(&self) {
        self.conn.fail_next_dials(1_000);
        self.server.cut_token(A);
        until("offline", || !self.connected()).await;
    }

    /// Another device of the user joins `channel`.
    fn phone_joins(&self, channel: i64) -> VirtualDevice {
        self.server.add_account(PHONE, 7, "me");
        let phone = self.server.virtual_device(PHONE);
        let auth = json!({"token": PHONE, "epoch": owncord_proto::PROTOCOL_EPOCH});
        phone.send("auth", auth);
        phone.send("voice_join", json!({"channel_id": channel}));
        phone
    }

    fn idle(&self) -> bool {
        *self.h.call_status().borrow() == CallStatus::Idle
    }

    fn on_server(&self) -> Option<i64> {
        self.server.call_of_token(A)
    }

    fn notices(&self) -> Vec<VoiceNotice> {
        let mut rx = self.h.take_voice_notices().unwrap();
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }
}

async fn sign_in(
    h: &ClientHandle,
    profile: &str,
    server: &FakeServer,
    conn: &MemConnector,
    clock: &ManualClock,
) -> SessionId {
    let params = ConnectParams {
        profile: profile.to_owned(),
        token: SecretString::from(A),
        connector: Arc::new(conn.clone()),
        history: server.history(),
        dms: server.dms(),
        assets: server.assets(),
        warm: None,
        search: server.search(),
        uploads: server.uploads(),
        profile_source: server.profile(),
        privacy_source: server.privacy(),
        channels_source: server.channel_routes(),
        config: SessionConfig::default(),
        clock: Arc::new(clock.clone()),
        identity_public_key: None,
        first_sign_in: false,
        leave_owed: false,
        account: None,
        server: None,
        media: None,
    };
    let sid = h.connect(params).await.unwrap();
    let state = h.connection_state(sid).unwrap();
    until("connected", || {
        matches!(*state.borrow(), ConnectionState::Connected { .. })
    })
    .await;
    h.set_voice_security(sid, test_security(UserId::new(7).unwrap()))
        .unwrap();
    sid
}

async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(120);
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The PC slept for a night in a call. Awake again it stays out of the
/// channel and says so, whether the server sends its whole state or replays
/// what was missed, and also when a frame from before the night is read only
/// now: at once, or after the client noticed the night.
#[tokio::test(start_paused = true)]
async fn a_call_does_not_come_back_by_itself_after_a_night() {
    for (full, late_frame, noticed) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let s = Setup::held().await;
        s.server.script(|x| x.force_full = full);
        s.clock.jump(8 * 60 * 60 * 1000);
        if noticed {
            let pings = s.sent("ping");
            until("noticed", || s.sent("ping") > pings).await;
        }
        if late_frame {
            let row = json!({"channel_id": 10, "user_id": 2, "username": "fox"});
            s.server.broadcast("voice_state", row);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        s.server.freeze_all();
        s.server
            .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
        until("ended", || s.idle()).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(s.server.auth_count(), 2);
        assert_eq!(s.sent("voice_join"), 1);
        assert_eq!(s.connects(), 1);
        assert!(s.idle());
        assert_eq!(s.h.ownership(s.sid), CallOwnership::None);
        assert_eq!(
            s.notices(),
            [VoiceNotice::EndedWhileAway {
                session: s.sid,
                channel: ch(10),
            }]
        );
        s.h.shutdown().await;
    }
}

/// A minute asleep is a drop like any other: the call is joined again.
#[tokio::test(start_paused = true)]
async fn a_call_comes_back_after_a_minute_asleep() {
    let s = Setup::held().await;
    s.server.script(|x| x.force_full = true);
    s.clock.jump(60 * 1000);
    s.server.freeze_all();
    until("joined again", || {
        s.sent("voice_join") == 2 && s.held_in() == Some(ch(10))
    })
    .await;
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

fn unanswered(session: SessionId, channel: i64) -> VoiceNotice {
    VoiceNotice::JoinRefused {
        session,
        channel: ch(channel),
        code: None,
    }
}

/// The connection drops after the server took a join and before its token
/// came. The user is not left in the channel without sound, and the next
/// click joins.
#[tokio::test(start_paused = true)]
async fn a_join_cut_before_its_token_leaves_nobody_behind() {
    for full in [false, true] {
        let s = Setup::new().await;
        s.server.script(|x| {
            x.cut_at_join = true;
            x.force_full = full;
        });
        s.h.join_voice(s.sid, ch(10)).unwrap();
        until("back, and left", || {
            s.server.auth_count() == 2 && s.sent("voice_leave") == 1
        })
        .await;
        assert_eq!(s.on_server(), None);
        s.h.join_voice(s.sid, ch(10)).unwrap();
        until("held", || s.held_in() == Some(ch(10))).await;
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(s.held_in(), Some(ch(10)));
        assert_eq!((s.on_server(), s.sent("voice_leave")), (Some(10), 1));
        assert_eq!(s.notices(), [unanswered(s.sid, 10)]);
        s.h.shutdown().await;
    }
}

/// The same while a call lost with the connection is joined again: that join
/// is made once more, behind the leave of the one that was cut off.
#[tokio::test(start_paused = true)]
async fn a_rejoin_cut_before_its_token_is_made_again() {
    for full in [false, true] {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.cut_at_join = true;
            x.force_full = true;
        });
        s.server.cut_token(A);
        until("cut off", || s.sent("voice_join") == 2).await;
        s.server.script(|x| x.force_full = full);
        until("held again", || s.connects() == 2).await;
        assert_eq!(s.server.auth_count(), 3);
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
        assert_eq!((s.sent("voice_join"), s.sent("voice_leave")), (3, 1));
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// The same on the way to another channel: the server made the switch, so
/// the call goes on there and is not taken for one of another device.
#[tokio::test(start_paused = true)]
async fn a_switch_cut_before_its_token_goes_on_in_the_new_channel() {
    for full in [false, true] {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.cut_at_join = true;
            x.force_full = full;
        });
        s.h.join_voice(s.sid, ch(11)).unwrap();
        until("held in 11", || s.held_in() == Some(ch(11))).await;
        tokio::time::sleep(Duration::from_secs(15)).await;
        assert_eq!(s.held_in(), Some(ch(11)));
        assert_eq!((s.on_server(), s.connects()), (Some(11), 2));
        assert_eq!(s.notices(), [unanswered(s.sid, 11)]);
        s.h.shutdown().await;
    }
}

/// Without a connection a click on a channel goes nowhere, and the server
/// does not keep a switch it cut off for long: the user in that channel after
/// the reconnect is their phone, whose call goes on there.
#[tokio::test(start_paused = true)]
async fn a_switch_that_came_to_nothing_takes_no_call_from_another_device() {
    // The last two: the PC slept for that time, and its monotonic clock
    // stood still.
    for (full, went_out, asleep) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
        (false, true, true),
    ] {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.force_full = full;
            x.cut_at_join = went_out;
        });
        if went_out {
            s.conn.fail_next_dials(1_000);
            s.h.join_voice(s.sid, ch(11)).unwrap();
            until("cut", || !s.connected()).await;
            if asleep {
                s.clock.jump(2 * 60 * 1000);
            } else {
                tokio::time::sleep(Duration::from_secs(40)).await;
            }
        } else {
            s.offline().await;
            s.h.join_voice(s.sid, ch(11)).unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // The server lets the call of this device go for the phone's.
        s.server
            .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
        let _phone = s.phone_joins(11);
        s.conn.fail_next_dials(0);
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel: ch(11) };
        until("on the phone", || s.h.ownership(s.sid) == elsewhere).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(s.server.call_of_token(PHONE), Some(11));
        let joins = 1 + usize::from(went_out);
        assert_eq!((s.sent("voice_join"), s.sent("voice_leave")), (joins, 0));
        assert_eq!(s.h.ownership(s.sid), elsewhere);
        let told = VoiceNotice::Disconnected {
            session: s.sid,
            channel: ch(10),
            end: CallEnd::OtherDevice,
        };
        assert_eq!(s.notices(), [unanswered(s.sid, 11), told]);
        s.h.shutdown().await;
    }
}

/// Such a click does not undo a switch that did go out before it.
#[tokio::test(start_paused = true)]
async fn a_click_without_a_connection_keeps_the_switch_before_it() {
    let s = Setup::held().await;
    s.server.script(|x| x.cut_at_join = true);
    s.conn.fail_next_dials(1_000);
    s.h.join_voice(s.sid, ch(11)).unwrap();
    until("cut", || !s.connected()).await;
    s.h.join_voice(s.sid, ch(12)).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    s.conn.fail_next_dials(0);
    until("held in 11", || s.held_in() == Some(ch(11))).await;
    assert_eq!(s.on_server(), Some(11));
    s.h.shutdown().await;
}

/// The server says the user is in a channel this client holds no token for:
/// it leaves there, and the next click joins.
#[tokio::test(start_paused = true)]
async fn a_join_the_server_already_has_is_left() {
    let s = Setup::new().await;
    s.server.script(|x| x.swallow_joins = true);
    let request = s.h.join_voice(s.sid, ch(10)).unwrap();
    let code = Some(WsErrorCode::AlreadyJoined);
    let refused = VoiceSignal::JoinFailed {
        request,
        code,
        sent: true,
        retry_after: None,
    };
    s.h.voice().on_signal(s.sid, refused);
    until("left", || s.sent("voice_leave") == 1).await;
    assert!(s.idle());
    s.h.shutdown().await;
}

/// Signed out everywhere, or banned: the call ends with the session, not
/// only once the user closes the page that says so. A call on another server
/// goes on.
#[tokio::test(start_paused = true)]
async fn a_call_ends_with_its_session() {
    let banned = json!({"type": "error", "payload": {"code": "BANNED", "message": "banned"}});
    for signed_out in [false, true] {
        let s = Setup::held().await;
        if signed_out {
            s.server.script(|x| x.reject_auth = true);
            s.server.cut_token(A);
        } else {
            s.server.inject_to(A, &banned.to_string());
        }
        until("ended", || s.idle()).await;
        let state = s.h.connection_state(s.sid).unwrap();
        assert!(matches!(*state.borrow(), ConnectionState::Terminal(_)));
        assert!(s.engine.directives().iter().any(|d| matches!(
            d,
            VoiceDirective::Disconnect {
                reason: DisconnectReason::SessionEnded,
                ..
            }
        )));
        assert_eq!(s.h.ownership(s.sid), CallOwnership::None);
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }

    let s = Setup::held().await;
    let other = FakeServer::new();
    other.add_account(A, 7, "me");
    let second = sign_in(
        &s.h,
        "two",
        &other,
        &MemConnector::new(other.clone()),
        &s.clock,
    )
    .await;
    other.inject_to(A, &banned.to_string());
    let state = s.h.connection_state(second).unwrap();
    until("over", || {
        matches!(*state.borrow(), ConnectionState::Terminal(_))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(s.held_in(), Some(ch(10)));
    s.h.shutdown().await;
}

fn ended(session: SessionId, end: CallEnd) -> VoiceNotice {
    VoiceNotice::Disconnected {
        session,
        channel: ch(10),
        end,
    }
}

/// The user loses the right to be in the channel: the server ends the call
/// with its broadcast and says why in an error of its own, in either order.
/// Such an error alone, or long after, is about something else.
#[tokio::test(start_paused = true)]
async fn a_call_ended_for_a_lost_right_is_told() {
    let why = json!({"type": "error", "payload": {
        "code": "FORBIDDEN", "message": "missing permission to join this voice channel",
    }});
    for (reason_first, apart, told) in [
        (false, Duration::from_millis(50), true),
        (true, Duration::from_millis(50), true),
        (false, Duration::from_secs(3), false),
        (true, Duration::from_secs(3), false),
    ] {
        let s = Setup::held().await;
        let say = || s.server.inject_to(A, &why.to_string());
        let leave = || {
            s.server
                .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
        };
        if reason_first {
            say()
        } else {
            leave()
        }
        tokio::time::sleep(apart).await;
        assert_eq!(
            s.held_in().is_some(),
            reason_first,
            "only the leave ends it"
        );
        if reason_first {
            leave()
        } else {
            say()
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(s.idle());
        let refused = ended(s.sid, CallEnd::Refused(WsErrorCode::Forbidden));
        assert_eq!(s.notices(), Vec::from_iter(told.then_some(refused)));
        s.h.shutdown().await;
    }
}

/// A refusal from before the call was about something else.
#[tokio::test(start_paused = true)]
async fn a_refusal_before_the_call_is_not_why_it_ended() {
    let s = Setup::new().await;
    let why = json!({"type": "error", "payload": {"code": "FORBIDDEN", "message": "read only"}});
    s.server.inject_to(A, &why.to_string());
    tokio::time::sleep(Duration::from_millis(50)).await;
    s.h.join_voice(s.sid, ch(10)).unwrap();
    until("held", || s.held_in().is_some()).await;
    s.server
        .broadcast("voice_leave", json!({"channel_id": 10, "user_id": 7}));
    until("ended", || s.idle()).await;
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

/// The reason in `voice_disconnected`, and the refusal of a call that was
/// lost with the connection, reach the user.
#[tokio::test(start_paused = true)]
async fn the_reason_a_call_ended_is_told() {
    for (reason, end) in [
        (
            "You were disconnected from voice by a moderator",
            CallEnd::Moderator,
        ),
        (
            "This voice channel was deleted or archived",
            CallEnd::ChannelGone,
        ),
    ] {
        let s = Setup::held().await;
        let frame = json!({
            "type": "voice_disconnected", "payload": {"channel_id": 10, "reason": reason},
        });
        s.server.inject_to(A, &frame.to_string());
        until("ended", || s.idle()).await;
        assert_eq!(s.notices(), [ended(s.sid, end)]);
        s.h.shutdown().await;
    }

    let s = Setup::held().await;
    s.server.script(|x| {
        x.force_full = true;
        x.refuse_joins = vec![(10, "CHANNEL_FULL")];
    });
    s.clock.jump(60 * 1000);
    s.server.freeze_all();
    until("refused", || s.sent("voice_join") == 2 && s.idle()).await;
    let full = CallEnd::Refused(WsErrorCode::ChannelFull);
    assert_eq!(s.notices(), [ended(s.sid, full)]);
    s.h.shutdown().await;
}

/// The user leaves while a fresh token for the call is on its way, and joins
/// the channel again: the late token is not the answer to that join.
#[tokio::test(start_paused = true)]
async fn a_late_token_of_a_call_that_was_left_joins_nothing() {
    let s = Setup::held().await;
    // The token is asked for once the connection is back; the fake server
    // forgot the call with it, so it leaves that to the test.
    s.server.cut_token(A);
    until("asked", || s.sent("voice_token_refresh") == 1).await;
    s.server.script(|x| x.hold_voice_tokens = true);
    s.h.leave_voice(s.sid);
    s.h.join_voice(s.sid, ch(10)).unwrap();
    until("asked again", || s.sent("voice_join") == 2).await;
    let late = json!({"type": "voice_token", "payload": {"channel_id": 10,
        "token": "late", "url": "/livekit", "is_key_holder": false}});
    s.server.inject_to(A, &late.to_string());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!((s.held_in(), s.connects()), (None, 1));
    s.server.release_voice_tokens();
    until("held", || s.held_in() == Some(ch(10))).await;
    let directives = s.engine.directives();
    let joined = directives.iter().rev().find_map(|d| match d {
        VoiceDirective::Connect { token, .. } => Some(token.0.expose_secret().to_owned()),
        _ => None,
    });
    assert_eq!(joined.as_deref(), Some("lk-token"));
    assert_eq!((s.on_server(), s.connects()), (Some(10), 2));
    s.h.shutdown().await;
}

/// The user joins a call on another server, and before that answers, the
/// server of the call they are leaving loses or moves it: they go where they
/// clicked.
#[tokio::test(start_paused = true)]
async fn a_lost_or_moved_call_does_not_undo_a_join_elsewhere() {
    for moved in [false, true] {
        let s = Setup::held().await;
        let other = FakeServer::new();
        other.add_account(A, 7, "me");
        other.script(|x| x.hold_voice_joins = true);
        let conn = MemConnector::new(other.clone());
        let second = sign_in(&s.h, "two", &other, &conn, &s.clock).await;
        s.h.join_voice(second, ch(10)).unwrap();
        if moved {
            let to = json!({"type": "voice_moved", "payload": {"to_channel_id": 11}});
            s.server.inject_to(A, &to.to_string());
        } else {
            s.server.script(|x| x.force_full = true);
            s.server.cut_token(A);
        }
        until("over here", || s.held_in().is_none()).await;
        other.release_voice_joins();
        let there = |o| matches!(o, CallOwnership::HeldHere(o) if o.channel == ch(10));
        until("held there", || there(s.h.ownership(second))).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(s.sent("voice_join"), 1);
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// The connection drops between a mute and its echo, and the user unmutes
/// before it is back: the row the replay brings still says muted, and is put
/// right once.
#[tokio::test(start_paused = true)]
async fn a_mute_undone_without_a_connection_is_taken_back() {
    let s = Setup::held().await;
    s.h.set_voice_muted(true);
    until("muted", || s.sent("voice_mute") == 1).await;
    s.offline().await;
    s.h.set_voice_muted(false);
    let row = json!({"channel_id": 10, "user_id": 7, "username": "me", "muted": true});
    s.server.broadcast("voice_state", row);
    s.conn.fail_next_dials(0);
    until("unmuted", || s.sent("voice_mute") == 2).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let mutes = s.server.client_frames_of(A, "voice_mute");
    let said: Vec<_> = mutes.iter().map(|f| &f["payload"]["muted"]).collect();
    assert_eq!(said, [&json!(true), &json!(false)]);
    assert_eq!(s.held_in(), Some(ch(10)));
    s.h.shutdown().await;
}
