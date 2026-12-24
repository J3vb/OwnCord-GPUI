//! A call lost with the connection is joined again until it is back: what
//! passes is waited out, and what the user or the server does ends it.

use owncord_client::{REJOIN_WITHIN, TeardownKind};
use owncord_voice_api::VoiceError;

use super::*;

impl Setup {
    /// The call in channel 10 is lost, and `refuse` answers each join of it.
    async fn lost(refuse: &'static str) -> Self {
        let s = Self::held().await;
        s.server.script(|x| {
            x.force_full = true;
            x.refuse_joins = vec![(10, refuse)];
        });
        s.server.cut_token(A);
        until("tried", || s.sent("voice_join") == 2).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(s.joining(), "{refuse}");
        s
    }

    /// The call in channel 10 is lost, and a join of it is out without an
    /// answer; the server takes the ones after it.
    async fn trying() -> Self {
        let s = Self::held().await;
        s.server.script(|x| {
            x.force_full = true;
            x.swallow_joins = true;
        });
        s.server.cut_token(A);
        until("tried", || s.sent("voice_join") == 2).await;
        s.server.script(|x| x.swallow_joins = false);
        assert!(s.joining());
        s
    }

    fn joining(&self) -> bool {
        matches!(*self.h.call_status().borrow(), CallStatus::Joining { channel, .. }
            if channel == ch(10))
    }

    /// Nothing is joined any more.
    async fn stays_out(&self) {
        let joins = self.sent("voice_join");
        tokio::time::sleep(REJOIN_WITHIN).await;
        assert!(self.idle());
        assert_eq!(self.sent("voice_join"), joins);
        assert_eq!(self.connects(), 1);
    }

    /// An answer to the last join.
    fn refuse_last(&self, mut why: serde_json::Value) {
        why["message"] = json!("refused");
        let joins = self.server.client_frames_of(A, "voice_join");
        let id = &joins.last().unwrap()["id"];
        let frame = json!({"type": "error", "id": id, "payload": why});
        self.server.inject_to(A, &frame.to_string());
    }
}

/// A second drop within the second a lost call waits before it is joined
/// again.
#[tokio::test(start_paused = true)]
async fn a_second_drop_right_after_the_first_ends_no_call() {
    let s = Setup::held().await;
    s.offline().await;
    let left = json!({"channel_id": 10, "user_id": 7});
    s.server.broadcast("voice_leave", left);
    s.conn.fail_next_dials(0);
    until("back", || s.connected()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    s.offline().await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(s.joining());
    s.conn.fail_next_dials(0);
    until("held again", || s.connects() == 2).await;
    assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

/// Trouble that passes: the voice server still starts, or the server is
/// busy.
#[tokio::test(start_paused = true)]
async fn a_refusal_that_passes_ends_no_call() {
    for code in ["VOICE_ERROR", "INTERNAL", "REQUEST_TIMEOUT", "RATE_LIMITED"] {
        let s = Setup::lost(code).await;
        s.server.script(|x| x.refuse_joins.clear());
        let from = Instant::now();
        until("held again", || s.connects() == 2).await;
        let took = from.elapsed().as_millis();
        assert!((1_800..2_600).contains(&took), "{code}: {took}");
        assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// The server lists the user by a join that was cut off: the next one waits
/// for its `voice_leave`. One that is not listed, and whose `voice_leave`
/// trails the token of the next join, does not end the call that is back.
#[tokio::test(start_paused = true)]
async fn a_late_leave_of_a_cut_join_does_not_end_the_call() {
    for (listed, full) in [(true, true), (true, false), (false, false)] {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.cut_at_join = listed;
            x.swallow_joins = !listed;
            x.force_full = true;
            x.silent_leaves = true;
        });
        s.server.cut_token(A);
        until("cut off", || s.sent("voice_join") == 2).await;
        s.server.script(|x| {
            x.swallow_joins = false;
            x.force_full = full;
        });
        if listed {
            tokio::time::sleep(Duration::from_secs(4)).await;
            assert_eq!((s.sent("voice_join"), s.joining()), (2, true));
        } else {
            // Something to resume after.
            let row = json!({"channel_id": 12, "user_id": 2, "username": "kim"});
            s.server.broadcast("voice_state", row);
            tokio::time::sleep(Duration::from_millis(50)).await;
            s.server.cut_token(A);
            until("held again", || s.connects() == 2).await;
        }
        let left = json!({"channel_id": 10, "user_id": 7});
        s.server.broadcast("voice_leave", left);
        until("held again", || s.connects() == 2).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!((s.held_in(), s.connects()), (Some(ch(10)), 2));
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// No answer in time counts as one, and the join may have been taken.
#[tokio::test(start_paused = true)]
async fn a_join_without_an_answer_is_made_again() {
    let s = Setup::trying().await;
    until("held again", || s.connects() == 2).await;
    tokio::time::sleep(Duration::from_secs(15)).await;
    assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
    assert_eq!((s.sent("voice_join"), s.sent("voice_leave")), (3, 1));
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

/// The server says how long it wants no join.
#[tokio::test(start_paused = true)]
async fn the_next_join_waits_as_long_as_the_server_wants() {
    let s = Setup::trying().await;
    s.refuse_last(json!({"code": "RATE_LIMITED", "retry_after_ms": 12_000}));
    let from = Instant::now();
    until("held again", || s.connects() == 2).await;
    let took = from.elapsed();
    assert!(took >= Duration::from_secs(12) && took < Duration::from_secs(16));
    s.h.shutdown().await;
}

/// The joins come further and further apart, and end five minutes after the
/// loss; the user hears it once.
#[tokio::test(start_paused = true)]
async fn a_lost_call_is_given_up_after_five_minutes() {
    let s = Setup::held().await;
    s.server.script(|x| {
        x.force_full = true;
        x.refuse_joins = vec![(10, "VOICE_ERROR")];
    });
    s.server.cut_token(A);
    let start = Instant::now();
    let mut at = Vec::new();
    while !s.idle() {
        if s.sent("voice_join") - 1 > at.len() {
            at.push(start.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let took = start.elapsed();
    assert!(took <= REJOIN_WITHIN + Duration::from_millis(10));
    assert!(took > REJOIN_WITHIN - Duration::from_secs(40));
    let waits: Vec<_> = at.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect();
    for (wait, least) in waits.iter().zip([2, 4, 8, 16, 30, 30, 30]) {
        assert!((least..=least * 5 / 4).contains(wait), "{waits:?}");
    }
    assert!(waits.len() >= 9);
    let failed = VoiceNotice::Failed {
        session: s.sid,
        channel: ch(10),
        error: VoiceError::Connect,
        was_connected: true,
    };
    s.stays_out().await;
    assert_eq!(s.notices(), [failed]);
    s.h.shutdown().await;
}

/// The PC sleeps while the call is joined again: awake, it stays out.
#[tokio::test(start_paused = true)]
async fn a_lost_call_does_not_come_back_after_a_night() {
    let s = Setup::lost("VOICE_ERROR").await;
    s.server.script(|x| x.refuse_joins.clear());
    s.clock.jump(8 * 60 * 60 * 1000);
    s.server.freeze_all();
    until("over", || s.idle()).await;
    s.stays_out().await;
    let channel = ch(10);
    let session = s.sid;
    assert_eq!(
        s.notices(),
        [VoiceNotice::EndedWhileAway { session, channel }]
    );
    s.h.shutdown().await;
}

/// The user leaves while the next join waits.
#[tokio::test(start_paused = true)]
async fn leaving_ends_a_call_that_waits_to_be_joined_again() {
    let s = Setup::lost("VOICE_ERROR").await;
    s.server.script(|x| x.refuse_joins.clear());
    s.h.leave_voice(s.sid);
    assert!(s.idle());
    s.stays_out().await;
    assert_eq!((s.on_server(), s.notices()), (None, vec![]));
    s.h.shutdown().await;
}

/// The user leaves while a join is out; its refusal comes after that, or its
/// token.
#[tokio::test(start_paused = true)]
async fn an_answer_after_the_user_left_changes_nothing() {
    for refused in [false, true] {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.force_full = true;
            x.hold_voice_joins = true;
        });
        s.server.cut_token(A);
        until("tried", || s.sent("voice_join") == 2).await;
        s.h.leave_voice(s.sid);
        assert!(s.idle());
        if refused {
            let codes = vec![(10, "VOICE_ERROR")];
            s.server.script(|x| x.refuse_joins = codes);
        }
        s.server.release_voice_joins();
        s.stays_out().await;
        assert_eq!((s.on_server(), s.notices()), (None, vec![]));
        s.h.shutdown().await;
    }
}

/// The user joins another channel while a join of the lost call is out, or
/// while the next one waits.
#[tokio::test(start_paused = true)]
async fn another_channel_takes_the_place_of_a_lost_call() {
    for out in [false, true] {
        let s = if out {
            let s = Setup::held().await;
            s.server.script(|x| {
                x.force_full = true;
                x.hold_voice_joins = true;
            });
            s.server.cut_token(A);
            until("tried", || s.sent("voice_join") == 2).await;
            s
        } else {
            Setup::lost("VOICE_ERROR").await
        };
        s.h.join_voice(s.sid, ch(11)).unwrap();
        until("asked", || s.sent("voice_join") == 3).await;
        s.server.release_voice_joins();
        until("held in 11", || s.held_in() == Some(ch(11))).await;
        tokio::time::sleep(REJOIN_WITHIN).await;
        assert_eq!((s.held_in(), s.on_server()), (Some(ch(11)), Some(11)));
        assert_eq!((s.sent("voice_join"), s.connects()), (3, 2));
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// The user goes on on their phone: this device takes nothing back, whether
/// it waits or a join is out that then fails.
#[tokio::test(start_paused = true)]
async fn a_lost_call_taken_on_another_device_stays_there() {
    for out in [false, true] {
        let s = if out {
            Setup::trying().await
        } else {
            Setup::lost("VOICE_ERROR").await
        };
        let _phone = s.phone_joins(11);
        until("over", || s.idle()).await;
        s.stays_out().await;
        assert_eq!(s.notices(), [ended(s.sid, CallEnd::OtherDevice)]);
        assert_eq!(s.server.call_of_token(PHONE), Some(11));
        let channel = ch(11);
        assert_eq!(
            s.h.ownership(s.sid),
            CallOwnership::ElsewhereOnAccount { channel }
        );
        s.h.shutdown().await;
    }
}

/// A moderator took the user out, or moved them, while they were away, and
/// that is told only while the call waits.
#[tokio::test(start_paused = true)]
async fn a_moderator_decides_about_a_lost_call() {
    let s = Setup::lost("VOICE_ERROR").await;
    let reason = "You were disconnected from voice by a moderator";
    let kicked = json!({"type": "voice_disconnected",
        "payload": {"channel_id": 10, "reason": reason}});
    s.server.inject_to(A, &kicked.to_string());
    until("over", || s.idle()).await;
    s.stays_out().await;
    assert_eq!(s.notices(), [ended(s.sid, CallEnd::Moderator)]);
    s.h.shutdown().await;

    let s = Setup::lost("VOICE_ERROR").await;
    let moved = json!({"type": "voice_moved", "payload": {"to_channel_id": 11}});
    s.server.inject_to(A, &moved.to_string());
    until("held in 11", || s.held_in() == Some(ch(11))).await;
    tokio::time::sleep(REJOIN_WITHIN).await;
    assert_eq!((s.on_server(), s.sent("voice_join")), (Some(11), 3));
    assert!(matches!(s.notices()[..], [VoiceNotice::Moved { .. }]));
    s.h.shutdown().await;
}

/// With two servers the lost call belongs to its own: the connection of the
/// other one does not touch it, and a call there takes its place, also one
/// that is refused.
#[tokio::test(start_paused = true)]
async fn a_lost_call_and_another_server() {
    for joins in [false, true] {
        let s = Setup::lost("VOICE_ERROR").await;
        let other = FakeServer::new();
        other.add_account(A, 7, "me");
        other.script(|x| x.refuse_joins = vec![(10, "CHANNEL_FULL")]);
        let conn = MemConnector::new(other.clone());
        let second = sign_in(&s.h, "two", &other, &conn, &s.clock).await;
        other.cut_token(A);
        until("back there", || other.auth_count() == 2).await;
        assert!(s.joining());
        s.server.script(|x| x.refuse_joins.clear());
        if !joins {
            until("held again", || s.connects() == 2).await;
            assert_eq!((s.held_in(), s.notices()), (Some(ch(10)), vec![]));
            s.h.shutdown().await;
            continue;
        }
        s.h.join_voice(second, ch(10)).unwrap();
        until("refused there", || s.idle()).await;
        s.stays_out().await;
        let refused = VoiceNotice::JoinRefused {
            session: second,
            channel: ch(10),
            code: Some(WsErrorCode::ChannelFull),
        };
        assert_eq!(s.notices(), [refused]);
        s.h.shutdown().await;
    }
}

/// A lost call ends with its session.
#[tokio::test(start_paused = true)]
async fn a_lost_call_ends_with_its_session() {
    let banned = json!({"type": "error", "payload": {"code": "BANNED", "message": "banned"}});
    for signs_out in [false, true] {
        let s = Setup::lost("VOICE_ERROR").await;
        if signs_out {
            s.h.teardown(s.sid, TeardownKind::SignOut).await;
        } else {
            s.server.inject_to(A, &banned.to_string());
        }
        until("over", || s.idle()).await;
        s.stays_out().await;
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// The connection stalls for longer than a join waits, and then goes on: the
/// answers to all the joins of that time come at once, and the first tokens
/// are of joins that were left.
#[tokio::test(start_paused = true)]
async fn a_late_token_of_an_earlier_try_is_not_taken() {
    let s = Setup::trying().await;
    s.server.script(|x| x.swallow_joins = true);
    until("third join", || s.sent("voice_join") == 4).await;
    assert_eq!((s.sent("voice_leave"), s.connects()), (2, 1));
    for n in 1..=3 {
        let token = json!({"channel_id": 10, "token": format!("try {n}"),
            "url": "/livekit", "direct_url": "", "is_key_holder": false});
        let frame = json!({"type": "voice_token", "payload": token});
        s.server.inject_to(A, &frame.to_string());
        tokio::time::sleep(Duration::from_secs(1)).await;
        if n < 3 {
            assert_eq!(s.connects(), 1, "{n}");
            let left = json!({"channel_id": 10, "user_id": 7});
            s.server.broadcast("voice_leave", left);
        }
    }
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!((s.held_in(), s.connects()), (Some(ch(10)), 2));
    let last = s
        .engine
        .directives()
        .into_iter()
        .rev()
        .find_map(|d| match d {
            VoiceDirective::Connect { token, .. } => Some(token.0.expose_secret().to_owned()),
            _ => None,
        });
    assert_eq!(last.as_deref(), Some("try 3"));
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

/// A join of the lost call got no answer, and the user goes on in the same
/// channel on their phone: the call stays there, whether this PC hears of it
/// when it is back or while it waits.
#[tokio::test(start_paused = true)]
async fn a_lost_call_taken_on_another_device_in_its_channel_stays_there() {
    for (offline, full) in [(true, true), (true, false), (false, false)] {
        let s = Setup::trying().await;
        if offline {
            s.offline().await;
        } else {
            until("given up", || s.sent("voice_leave") == 1).await;
        }
        let joins = s.sent("voice_join");
        let _phone = s.phone_joins(10);
        s.server.script(|x| x.force_full = full);
        s.conn.fail_next_dials(0);
        let elsewhere = CallOwnership::ElsewhereOnAccount { channel: ch(10) };
        until("on the phone", || s.h.ownership(s.sid) == elsewhere).await;
        s.stays_out().await;
        assert_eq!(s.sent("voice_join"), joins);
        assert_eq!(s.server.call_of_token(PHONE), Some(10));
        let told = VoiceNotice::Disconnected {
            session: s.sid,
            channel: ch(10),
            end: CallEnd::OtherDevice,
        };
        assert_eq!(s.notices(), [told]);
        s.h.shutdown().await;
    }
}

/// The same row, from the join itself, and the connection drops again before
/// the server says that it was left: the call still comes back.
#[tokio::test(start_paused = true)]
async fn a_drop_before_the_leave_of_a_cut_join_ends_no_call() {
    let s = Setup::held().await;
    s.server.script(|x| {
        x.force_full = true;
        x.cut_at_join = true;
        x.silent_leaves = true;
    });
    s.server.cut_token(A);
    until("listed", || s.server.auth_count() == 3 && s.connected()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    s.offline().await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(s.joining());
    s.server.script(|x| x.force_full = true);
    s.conn.fail_next_dials(0);
    until("held again", || s.held_in() == Some(ch(10))).await;
    assert_eq!((s.on_server(), s.notices()), (Some(10), vec![]));
    s.h.shutdown().await;
}

/// A join of the lost call is out when something else ends or replaces it:
/// that server may have made it, so it is left there.
#[tokio::test(start_paused = true)]
async fn a_join_that_is_given_up_is_left() {
    for ended in ["kicked", "elsewhere"] {
        let s = Setup::trying().await;
        let before = s.sent("voice_leave");
        if ended == "kicked" {
            let why = json!({"channel_id": 10, "reason": "disconnected_by_moderator"});
            let frame = json!({"type": "voice_disconnected", "payload": why});
            s.server.inject_to(A, &frame.to_string());
        } else {
            let other = FakeServer::new();
            other.add_account(A, 7, "me");
            let conn = MemConnector::new(other.clone());
            let second = sign_in(&s.h, "two", &other, &conn, &s.clock).await;
            s.h.join_voice(second, ch(11)).unwrap();
            until("held there", || s.connects() == 2).await;
        }
        until("left", || s.sent("voice_leave") == before + 1).await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!((s.sent("voice_leave"), s.on_server()), (before + 1, None));
        assert_eq!(s.sent("voice_join"), 2);
        s.h.shutdown().await;
    }
}

/// The five minutes count from when the server was last heard, also when the
/// connection goes on and the end of the call is among what was missed.
#[tokio::test(start_paused = true)]
async fn the_time_away_counts_after_a_resume() {
    let s = Setup::held().await;
    s.offline().await;
    s.clock.jump(4 * 60 * 1000);
    s.server
        .script(|x| x.refuse_joins = vec![(10, "VOICE_ERROR")]);
    let left = json!({"channel_id": 10, "user_id": 7});
    s.server.broadcast("voice_leave", left);
    s.conn.fail_next_dials(0);
    until("tried", || s.sent("voice_join") > 1).await;
    assert!(s.joining());
    tokio::time::sleep(Duration::from_secs(62)).await;
    assert!(s.idle());
    s.h.shutdown().await;
}

/// Signed in again, and the server has not said yet where the user is: the
/// lost call is not joined before that, or it would take the call off another
/// device.
#[tokio::test(start_paused = true)]
async fn a_lost_call_waits_for_where_the_user_is() {
    let s = Setup::lost("VOICE_ERROR").await;
    s.offline().await;
    let joins = s.sent("voice_join");
    let _phone = s.phone_joins(11);
    s.server.script(|x| {
        x.refuse_joins.clear();
        x.force_full = true;
        x.hold_ready = true;
    });
    let auths = s.server.auth_count();
    s.conn.fail_next_dials(0);
    until("signed in", || s.server.auth_count() == auths + 1).await;
    tokio::time::sleep(Duration::from_secs(40)).await;
    assert_eq!((s.sent("voice_join"), s.joining()), (joins, true));
    s.server.release_ready();
    until("on the phone", || s.idle()).await;
    s.stays_out().await;
    assert_eq!(s.sent("voice_join"), joins);
    assert_eq!(s.server.call_of_token(PHONE), Some(11));
    s.h.shutdown().await;
}
