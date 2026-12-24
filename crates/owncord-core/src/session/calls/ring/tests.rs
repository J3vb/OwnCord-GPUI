use super::*;

const ME: i64 = 1;

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

fn user(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// `(channel, user)` pairs.
struct Roster(Vec<(i64, i64)>);

impl Rooms for Roster {
    fn mine(&self) -> Option<ChannelId> {
        self.0.iter().find(|(_, u)| *u == ME).map(|(c, _)| ch(*c))
    }
    fn others_in(&self, channel: ChannelId) -> bool {
        self.0.iter().any(|(c, u)| ch(*c) == channel && *u != ME)
    }
}

fn frame(channel: i64, from: i64) -> CallIncoming {
    serde_json::from_value(serde_json::json!({
        "channel_id": channel, "from_user": from, "username": format!("u{from}")
    }))
    .unwrap()
}

fn missed(events: &[CallEvent]) -> Vec<ChannelId> {
    events
        .iter()
        .filter_map(|e| match e {
            CallEvent::Missed(c) => Some(c.channel),
            CallEvent::Ringing(_) | CallEvent::Replaced(_) => None,
        })
        .collect()
}

#[test]
fn a_ring_is_missed_when_its_window_ends_or_the_ringer_leaves() {
    let now = Instant::now();
    let there = Roster(vec![(100, 2)]);
    let mut c = Calls::default();
    assert!(matches!(
        c.ring(&frame(100, 2), &there, now)[..],
        [CallEvent::Ringing(_)]
    ));
    assert_eq!(c.next_deadline(), Some(now + RING_WINDOW));
    assert!(c.expire(now + Duration::from_secs(29)).is_empty());
    assert_eq!(missed(&c.expire(now + RING_WINDOW)), [ch(100)]);
    assert_eq!(c.view(), CallsView::default());

    c.ring(&frame(100, 2), &there, now);
    assert!(c.sync(&there, now).is_empty(), "still there");
    assert_eq!(missed(&c.sync(&Roster(vec![]), now)), [ch(100)]);
}

#[test]
fn a_repeated_ring_starts_the_window_over_without_a_second_notice() {
    let now = Instant::now();
    let there = Roster(vec![(100, 2)]);
    let mut c = Calls::default();
    c.ring(&frame(100, 2), &there, now);
    let later = now + Duration::from_secs(20);
    assert!(c.ring(&frame(100, 2), &there, later).is_empty());
    assert!(c.expire(now + RING_WINDOW).is_empty());
    assert_eq!(c.next_deadline(), Some(later + RING_WINDOW));
}

#[test]
fn a_second_call_replaces_the_first() {
    let now = Instant::now();
    let there = Roster(vec![(100, 2), (101, 3)]);
    let mut c = Calls::default();
    c.ring(&frame(100, 2), &there, now);
    let events = c.ring(&frame(101, 3), &there, now);
    assert!(
        matches!(&events[..], [CallEvent::Replaced(old), CallEvent::Ringing(new)]
        if old.channel == ch(100) && new.channel == ch(101))
    );
    assert_eq!(c.view().incoming.unwrap().channel, ch(101));
}

#[test]
fn being_in_the_room_on_any_device_or_declining_elsewhere_stops_the_ring() {
    let now = Instant::now();
    let there = Roster(vec![(100, 2)]);
    let mut c = Calls::default();
    c.ring(&frame(100, 2), &there, now);
    let answered = Roster(vec![(100, 2), (100, ME)]);
    assert!(c.sync(&answered, now).is_empty(), "answered, not missed");
    assert!(c.view().incoming.is_none());
    assert!(c.ring(&frame(100, 3), &answered, now).is_empty());
    assert!(c.view().incoming.is_none(), "a call the user is in");

    c.ring(&frame(100, 2), &there, now);
    c.declined(ch(101), user(ME), user(ME));
    assert!(c.view().incoming.is_some(), "another DM's decline");
    c.declined(ch(100), user(ME), user(ME));
    assert!(c.view().incoming.is_none());
}

#[test]
fn the_own_ring_ends_declined_only_once_everybody_declined() {
    let now = Instant::now();
    let mut c = Calls::default();
    c.rang(ch(100), vec![user(2), user(3)], false, now);
    c.declined(ch(100), user(2), user(ME));
    let out = c.view().outgoing.unwrap();
    assert!(matches!(out.phase, RingPhase::Ringing { .. }));
    assert_eq!(&*out.pending, &[user(3)]);
    c.declined(ch(100), user(2), user(ME));
    c.declined(ch(100), user(3), user(ME));
    assert_eq!(c.view().outgoing.unwrap().phase, RingPhase::Declined);
    c.rang(ch(100), vec![user(3)], false, now);
    assert!(c.expire(now + RING_WINDOW).is_empty());
    assert_eq!(c.view().outgoing.unwrap().phase, RingPhase::NoAnswer);
    assert_eq!(c.next_deadline(), None);
}

#[test]
fn the_own_ring_ends_when_somebody_joins_or_the_caller_leaves() {
    let now = Instant::now();
    let mut c = Calls::default();
    let alone = Roster(vec![(100, ME)]);
    c.rang(ch(100), vec![user(2)], true, now);
    c.sync(&alone, now);
    assert_eq!(c.view().outgoing.unwrap().phase, RingPhase::Offline);
    c.sync(&Roster(vec![(100, ME), (100, 2)]), now);
    assert!(c.view().outgoing.is_none());
    assert_eq!(
        c.view().answered.map(|a| (a.channel, a.alone)),
        Some((ch(100), false))
    );
    let later = now + Duration::from_secs(60);
    c.sync(&alone, later);
    let a = c.view().answered.unwrap();
    assert!(a.alone && a.since == now.into_std(), "the same call");
    c.rang(ch(100), vec![user(2)], false, later);
    c.sync(&Roster(vec![]), later);
    assert_eq!(c.view(), CallsView::default());
}

#[test]
fn a_ring_refused_for_a_waiting_request_marks_the_dm_until_they_show_up() {
    let now = Instant::now();
    let mut c = Calls::default();
    c.rang(ch(100), vec![user(2)], false, now);
    c.ring_refused(ch(100), Some(WsErrorCode::CallRequiresAcceptance));
    assert!(c.view().outgoing.is_none());
    assert_eq!(&*c.view().waiting, &[ch(100)]);
    c.message_from_other(ch(100));
    assert!(c.view().waiting.is_empty());

    c.ring_refused(ch(100), Some(WsErrorCode::Forbidden));
    assert!(c.view().waiting.is_empty(), "another refusal says nothing");
    c.ring_refused(ch(100), Some(WsErrorCode::CallRequiresAcceptance));
    c.sync(&Roster(vec![(100, 2)]), now);
    assert!(c.view().waiting.is_empty());
}

#[test]
fn a_dm_that_is_gone_keeps_nothing() {
    let now = Instant::now();
    let mut c = Calls::default();
    c.ring(&frame(100, 2), &Roster(vec![(100, 2)]), now);
    c.ring_refused(ch(100), Some(WsErrorCode::CallRequiresAcceptance));
    c.forget(ch(100));
    assert_eq!(c.view(), CallsView::default());
}
