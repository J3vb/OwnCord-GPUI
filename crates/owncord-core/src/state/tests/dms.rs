//! DMs in the domain state: the list and its counters across `ready`,
//! `dm_channel_open`, `dm_channel_close`, live messages and `GET /dms`.

use super::*;
use owncord_proto::payloads::{ChatDeleted, DmSummary, ReadState};

fn c(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn summary(channel: i64, unread: u32, last: i64) -> DmSummary {
    serde_json::from_value(serde_json::json!({
        "channel_id": channel,
        "recipients": [{"id": channel + 100, "username": "peer", "status": "online"}],
        "last_message_id": last, "last_message": "x", "last_message_at": "",
        "unread_count": unread, "mention_count": 0
    }))
    .unwrap()
}

fn message(channel: i64, id: i64) -> ChatMessage {
    serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": channel,
        "user": {"id": 2, "username": "u2"},
        "content": "new", "timestamp": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

fn ready(s: &mut DomainState, dms: Option<&[DmSummary]>) -> Vec<DeltaKind> {
    s.apply_ready_all(&[], Capabilities::default(), &[], None, None, dms)
}

fn unread(s: &DomainState, channel: i64) -> Option<u32> {
    s.unread(c(channel)).map(|u| u.unread)
}

#[test]
fn ready_seeds_dm_counters_and_a_ready_without_dms_keeps_them() {
    let mut s = DomainState::new();
    let d = ready(&mut s, Some(&[summary(40, 3, 9)]));
    assert!(
        d.iter()
            .any(|k| matches!(k, DeltaKind::DmsChanged { dms } if dms.len() == 1))
    );
    assert_eq!(unread(&s, 40), Some(3));
    // A live message counts like a channel's.
    s.apply_chat_message(&message(40, 10), Rev::default());
    assert_eq!(unread(&s, 40), Some(4));
    // An older caller's `ready` without DMs drops neither the DM nor its
    // counters.
    ready(&mut s, None);
    assert!(s.is_open_dm(c(40)));
    assert_eq!(unread(&s, 40), Some(4));
}

/// A `dm_channel_open` for a DM already held (a rename, a member change)
/// carries no read pointer: the live counters stay.
#[test]
fn an_open_summary_of_a_held_dm_keeps_its_live_counters() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 1, 9)]));
    s.apply_chat_message(&message(40, 10), Rev::default());
    assert_eq!(unread(&s, 40), Some(2));
    s.apply_dm_open(&summary(40, 0, 9));
    assert_eq!(unread(&s, 40), Some(2));
    // A DM new to the list takes the summary's counters.
    let d = s.apply_dm_open(&summary(41, 5, 3));
    assert_eq!(unread(&s, 41), Some(5));
    assert!(d.iter().any(|k| matches!(k, DeltaKind::DmsChanged { .. })));
}

#[test]
fn closing_a_dm_drops_its_window_counters_and_typing() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 1, 9)]));
    s.open_window(WindowKey(c(40)), true);
    let d = s.apply_dm_close(c(40));
    assert!(matches!(d[0], DeltaKind::ChannelRemoved { channel } if channel == c(40)));
    assert!(matches!(&d[1], DeltaKind::DmsChanged { dms } if dms.is_empty()));
    assert!(s.window(WindowKey(c(40))).is_none());
    assert_eq!(unread(&s, 40), None);
    assert!(s.apply_dm_close(c(40)).is_empty());
}

/// A `GET /dms` list read while frames kept arriving: a message and a close
/// that came in after the read win over the list.
#[test]
fn a_list_read_before_live_frames_does_not_undo_them() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 0, 9), summary(41, 0, 2)]));
    let closes = s.dm_closes();
    // The list is read now; then a message and a close arrive.
    let stale = [summary(40, 0, 9), summary(41, 0, 2), summary(42, 4, 1)];
    s.apply_chat_message(&message(40, 10), Rev::default());
    s.apply_dm_close(c(41));
    s.apply_dm_list(&stale, closes);
    assert_eq!(unread(&s, 40), Some(1));
    assert_eq!(
        s.dm_list()
            .iter()
            .find(|r| r.id == c(40))
            .unwrap()
            .last_message,
        MessageId::new(10)
    );
    assert!(!s.is_open_dm(c(41)));
    // A DM new to the list joins with its counters.
    assert_eq!(unread(&s, 42), Some(4));
    // A list read after the close may bring the DM back (reopened).
    s.apply_dm_list(&[summary(41, 0, 2)], s.dm_closes());
    assert!(s.is_open_dm(c(41)));
}

fn named(channel: i64, name: &str) -> DmSummary {
    let mut s = summary(channel, 0, 0);
    s.name = name.to_owned();
    s.is_group = true;
    s
}

fn name_of(s: &DomainState, channel: i64) -> Option<String> {
    s.dm_list()
        .iter()
        .find(|r| r.id == c(channel))
        .map(|r| r.name.to_string())
}

/// A group route's reply shows the change at once, and a group that is new
/// to the list joins it with its counters.
#[test]
fn a_group_route_reply_is_applied_like_an_open_frame() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[named(40, "old")]));
    let marks = s.dm_marks();
    let d = s.apply_dm_reply(&named(40, "new"), marks);
    assert!(d.iter().any(|k| matches!(k, DeltaKind::DmsChanged { .. })));
    assert_eq!(name_of(&s, 40).as_deref(), Some("new"));
    let d = s.apply_dm_reply(&named(41, "fresh"), s.dm_marks());
    assert!(d.iter().any(|k| matches!(k, DeltaKind::DmsChanged { .. })));
    assert_eq!(name_of(&s, 41).as_deref(), Some("fresh"));
}

/// Edge case: the viewer was removed while the route was in flight. The
/// reply arrives after `dm_channel_close` and must not bring the group back.
#[test]
fn a_group_route_reply_after_a_close_does_not_bring_the_group_back() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[named(40, "old")]));
    let marks = s.dm_marks();
    s.apply_dm_close(c(40));
    let d = s.apply_dm_reply(&named(40, "old"), marks);
    assert!(d.iter().all(|k| !matches!(k, DeltaKind::DmsChanged { .. })));
    assert!(!s.is_open_dm(c(40)));
    // A request begun after the close may reopen it (added again).
    s.apply_dm_reply(&named(40, "again"), s.dm_marks());
    assert!(s.is_open_dm(c(40)));
}

/// A `ready` that arrived while the route was in flight holds the whole
/// list: a reply begun before it must not bring back a group it left out.
#[test]
fn a_group_route_reply_from_before_a_ready_does_not_bring_the_group_back() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[named(40, "old")]));
    let marks = s.dm_marks();
    // Removed while disconnected: the next ready leaves the group out.
    ready(&mut s, Some(&[]));
    s.apply_dm_reply(&named(40, "old"), marks);
    assert!(!s.is_open_dm(c(40)));
    // A list read begun before that ready is as old.
    s.apply_dm_list(&[named(40, "old")], marks.closes);
    assert!(!s.is_open_dm(c(40)));
}

/// A `dm_channel_open` that arrived while the route was in flight is at
/// least as new as the reply: a reply that lost the race must not undo it.
#[test]
fn a_group_route_reply_does_not_undo_a_newer_open_frame() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[named(40, "old")]));
    let marks = s.dm_marks();
    // Another member renamed it again after ours; its frame came first.
    s.apply_dm_open(&named(40, "theirs"));
    s.apply_dm_reply(&named(40, "ours"), marks);
    assert_eq!(name_of(&s, 40).as_deref(), Some("theirs"));
}

/// A deleted last line is blanked at once, a list read before the delete
/// does not bring it back, and the message before it is accepted.
#[test]
fn a_deleted_message_leaves_the_dm_row() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    let preview = |s: &DomainState| {
        let row = s.dm_list()[0].clone();
        (row.last_message, row.preview.text().to_owned())
    };
    let gone = ChatDeleted {
        message_id: MessageId::new(9).unwrap(),
        channel_id: c(40),
    };
    s.apply_chat_deleted(&gone);
    assert!(s.take_dm_list_stale());
    assert_eq!(preview(&s), (MessageId::new(9), String::new()));
    s.apply_dm_list(&[summary(40, 0, 9)], s.dm_closes());
    assert_eq!(preview(&s), (MessageId::new(9), String::new()));
    s.apply_dm_list(&[summary(40, 0, 7)], s.dm_closes());
    assert_eq!(preview(&s), (MessageId::new(7), "x".to_owned()));
}

#[test]
fn a_new_name_reaches_the_dm_row() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    let update = serde_json::from_value(serde_json::json!({
        "user_id": 140, "username": "peer", "display_name": "Nick"
    }))
    .unwrap();
    let d = s.apply_user_update(&update);
    assert!(d.iter().any(|k| matches!(k, DeltaKind::DmsChanged { .. })));
    assert_eq!(&*s.dm_list()[0].peers[0].display_name, "Nick");
    assert!(s.apply_user_update(&update).is_empty());
}

/// Edge case: the newest message is deleted before the conversation is read.
#[test]
fn a_newest_message_deleted_unread_leaves_no_badge() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    s.apply_chat_message(&message(40, 10), Rev::default());
    s.apply_chat_deleted(&ChatDeleted {
        message_id: MessageId::new(10).unwrap(),
        channel_id: c(40),
    });
    s.open_window(WindowKey(c(40)), true);
    let t = s.begin_fetch(WindowKey(c(40))).unwrap();
    let page = MessagePage {
        messages: vec![message(40, 9)].into(),
        has_more: false,
    };
    s.finish_fetch(t, &[page], true, true, Rev(1));
    s.set_read_panes(ReadPanes {
        reading: [None, Some(c(40)), None],
        live: [None, Some(c(40)), None],
    });
    assert_eq!(unread(&s, 40), Some(0));
}

fn replayed(s: &mut DomainState, m: &ChatMessage) {
    let arrival = Arrival {
        replayed: true,
        hidden: false,
    };
    s.apply_message(m, arrival, Rev::default());
}

#[test]
fn a_replayed_mention_counts_but_not_a_replayed_here() {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: "me".into(),
    });
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    let mentions = |s: &DomainState| s.unread(c(40)).unwrap().mentions;

    let mut here = message(40, 10);
    here.mentions_everyone = true;
    here.mentions_here = true;
    replayed(&mut s, &here);
    assert_eq!(mentions(&s), 0);

    let mut named = message(40, 11);
    named.mentions = vec![UserId::new(1).unwrap()];
    replayed(&mut s, &named);
    // The same frame again, and a live one: the server's total counts those.
    replayed(&mut s, &named);
    let mut live = message(40, 12);
    live.mentions = vec![UserId::new(1).unwrap()];
    s.apply_chat_message(&live, Rev::default());
    assert_eq!(mentions(&s), 1);
    assert_eq!(unread(&s, 40), Some(3));
}

#[test]
fn a_replayed_mention_that_was_deleted_is_taken_back() {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: "me".into(),
    });
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    let mut named = message(40, 10);
    named.mentions = vec![UserId::new(1).unwrap()];
    replayed(&mut s, &named);
    let deleted = ChatDeleted {
        message_id: MessageId::new(10).unwrap(),
        channel_id: c(40),
    };
    s.apply_chat_deleted(&deleted);
    s.apply_chat_deleted(&deleted);
    assert_eq!(s.unread(c(40)).unwrap().mentions, 0);
}

#[test]
fn a_replayed_mention_the_server_already_counted_is_not_counted_twice() {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: "me".into(),
    });
    ready(&mut s, Some(&[summary(40, 0, 9)]));
    s.apply_mention_count(c(40), 1);
    let mut named = message(40, 10);
    named.mentions = vec![UserId::new(1).unwrap()];
    replayed(&mut s, &named);
    assert_eq!(s.unread(c(40)).unwrap().mentions, 1);
    named.id = MessageId::new(11).unwrap();
    replayed(&mut s, &named);
    assert_eq!(s.unread(c(40)).unwrap().mentions, 2);
}

fn group(channel: i64) -> DmSummary {
    serde_json::from_value(serde_json::json!({
        "channel_id": channel, "is_group": true, "name": "trip",
        "recipients": [{"id": 2, "username": "bo", "status": "online"}],
        "last_message_id": 0, "last_message": "", "last_message_at": "",
        "unread_count": 0, "mention_count": 0
    }))
    .unwrap()
}

fn in_call(user: i64, channel: i64) -> VoiceStateRow {
    serde_json::from_value(serde_json::json!({
        "user_id": user, "channel_id": channel, "username": format!("u{user}")
    }))
    .unwrap()
}

/// Nobody tells somebody outside a group who leaves its call, so its roster
/// goes with the group. The call the viewer is in stays.
#[test]
fn the_call_of_a_group_left_is_forgotten() {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    ready(&mut s, Some(&[group(40)]));
    for user in [2, 3] {
        s.apply_voice_state(&in_call(user, 40));
    }
    s.apply_voice_state(&in_call(4, 41));
    s.apply_dm_close(c(40));
    assert!(s.forget_call(c(40)));
    assert!(!s.forget_call(c(40)));
    assert_eq!(s.voice_users_in(c(40)).count(), 0);
    assert_eq!(s.voice_users_in(c(41)).count(), 1);

    s.apply_voice_state(&in_call(1, 41));
    assert!(!s.forget_call(c(41)));
    assert_eq!(s.voice_users_in(c(41)).count(), 2);
}

/// The sender takes one of two unread messages back, then the other.
#[test]
fn a_deleted_message_is_no_longer_unread_in_its_dm() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 1, 9)]));
    s.apply_chat_message(&message(40, 10), Rev::default());
    assert_eq!(unread(&s, 40), Some(2));
    for (gone, left) in [(10, 1), (9, 0)] {
        s.apply_chat_deleted(&ChatDeleted {
            message_id: MessageId::new(gone).unwrap(),
            channel_id: c(40),
        });
        assert_eq!(unread(&s, 40), Some(left));
    }
}

/// `dm_channel_open` names no message, so the list says what was already in
/// a DM that opened; one that was open keeps what it counted.
#[test]
fn a_dm_that_opened_takes_its_counters_from_the_next_list() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(41, 0, 3)]));
    let mut opened = summary(40, 0, 9);
    (opened.last_message_id, opened.last_message) = (None, String::new());
    s.apply_dm_open(&opened);
    assert!(s.take_dm_list_stale());
    s.apply_dm_list(&[summary(40, 1, 9), summary(41, 1, 3)], s.dm_closes());
    assert_eq!(unread(&s, 40), Some(1));
    assert_eq!(unread(&s, 41), Some(0));
    assert_eq!(s.dm_list()[0].preview.text(), "x");
    s.apply_dm_open(&opened);
    assert!(!s.take_dm_list_stale());
}

/// What the server counted before a message arrived cannot be added up with
/// it: the list is read again.
#[test]
fn a_message_that_overtakes_the_list_of_an_opened_dm_asks_for_another() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[]));
    let mut opened = summary(40, 0, 7);
    opened.last_message_id = None;
    s.apply_dm_open(&opened);
    assert!(s.take_dm_list_stale());
    s.apply_chat_message(&message(40, 9), Rev::default());
    s.apply_dm_list(&[summary(40, 1, 7)], s.dm_closes());
    assert!(s.take_dm_list_stale());
    s.apply_dm_list(&[summary(40, 2, 9)], s.dm_closes());
    assert_eq!(unread(&s, 40), Some(2));
    assert!(!s.take_dm_list_stale());
}

/// A list asked for after a message arrived and without it: the message was
/// deleted, and asking again would say the same.
#[test]
fn a_list_without_a_message_that_is_gone_is_not_read_again() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[]));
    let mut opened = summary(40, 0, 7);
    opened.last_message_id = None;
    s.apply_dm_open(&opened);
    s.apply_chat_message(&message(40, 9), Rev::default());
    assert!(s.take_dm_list_stale());
    s.apply_dm_list(&[summary(40, 1, 7)], s.dm_closes());
    assert!(!s.take_dm_list_stale());
    assert_eq!(unread(&s, 40), Some(1));
}

/// Opening a DM reads the list too. That list may be older than a delete
/// that left nothing unread, so only the one asked for after it is believed.
#[test]
fn a_list_read_before_a_delete_does_not_bring_the_unread_mark_back() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[summary(40, 1, 9)]));
    s.apply_chat_deleted(&ChatDeleted {
        message_id: MessageId::new(9).unwrap(),
        channel_id: c(40),
    });
    assert!(s.take_dm_list_stale());
    s.apply_dm_list(&[summary(40, 1, 9)], s.dm_closes());
    assert_eq!(unread(&s, 40), Some(0));
    s.apply_dm_reread(&[summary(40, 1, 7)], s.dm_closes());
    assert_eq!(unread(&s, 40), Some(1));
}

/// The server's own word on what is read wins over a list read before it.
#[test]
fn an_opened_dm_that_was_read_keeps_that_when_its_list_arrives() {
    let mut s = DomainState::new();
    ready(&mut s, Some(&[]));
    let mut opened = summary(40, 0, 7);
    opened.last_message_id = None;
    s.apply_dm_open(&opened);
    s.apply_read_state(&ReadState {
        channel_id: c(40),
        last_read_message_id: 7,
        unread_count: 0,
        mention_count: 0,
    });
    s.apply_dm_list(&[summary(40, 1, 7)], s.dm_closes());
    assert_eq!(unread(&s, 40), Some(0));
}
