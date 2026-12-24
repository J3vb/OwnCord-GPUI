//! Windows that may miss messages: nothing past the gap counts as read, no
//! row goes where it would hide one, and unsent messages stay at the end.

use owncord_proto::SessionId;
use owncord_proto::payloads::{ActivityEntry, AroundPage};

use super::*;
use crate::accumulator::DeltaView;
use crate::delta::{Delta, DeltaGroup};

const CH: i64 = 5;

fn c() -> ChannelId {
    ChannelId::new(CH).unwrap()
}

fn w() -> WindowKey {
    WindowKey(c())
}

fn id(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
}

fn wire(id: i64) -> ChatMessage {
    serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": CH,
        "user": {"id": 2, "username": "u2"},
        "content": format!("m{id}"), "timestamp": "2026-12-16T00:00:00Z"
    }))
    .unwrap()
}

/// The messages `ids`, newest first like the server's latest page.
fn page(ids: std::ops::RangeInclusive<i64>, has_more: bool) -> MessagePage {
    MessagePage {
        messages: ids.rev().map(wire).collect(),
        has_more,
    }
}

fn ids(s: &DomainState) -> Vec<i64> {
    let rows = s.window(w()).unwrap().rows();
    rows.filter_map(|r| r.server_id().map(MessageId::get))
        .collect()
}

/// #general with `unread` of its messages up to `last` unread, on screen and
/// read to its end, holding `held`.
fn reading(unread: u32, last: i64, held: std::ops::RangeInclusive<i64>) -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    let read = last - i64::from(unread);
    let channel: ReadyChannel = serde_json::from_value(serde_json::json!({
        "id": CH, "name": "general", "type": "text", "position": 0, "unread_count": unread,
        "mention_count": 0, "last_read_message_id": read, "last_message_id": last
    }))
    .unwrap();
    s.apply_ready(&[channel], Capabilities::default(), &[], None);
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page(held, true)], true, true, Rev(1));
    s.set_read_panes(ReadPanes {
        reading: [Some(c()), None, None],
        live: [Some(c()), None, None],
    });
    s
}

fn read_to(s: &DomainState) -> Option<i64> {
    s.unread(c()).unwrap().last_read.map(MessageId::get)
}

fn send(s: &mut DomainState, seed: u8) -> ClientMessageId {
    let sent = s
        .outbox_mut()
        .enqueue(c(), "hi", 1_800_000_000_000 + u64::from(seed), [seed; 16])
        .unwrap();
    s.echo_appended(sent, c());
    sent
}

fn send_ok(sent: ClientMessageId, message: i64) -> ChatSendOk {
    ChatSendOk {
        message_id: id(message),
        timestamp: owncord_proto::payloads::Timestamp("2026-12-16T00:00:01Z".into()),
        client_message_id: Some(sent),
        deduplicated: true,
        skipped_attachment_ids: Vec::new(),
    }
}

/// A message the server had stored long ago (its answer was lost) is
/// confirmed on a retry: its row belongs to history that is not loaded, and
/// the next older page starts at the rows that are.
#[test]
fn a_row_older_than_the_loaded_history_waits_for_its_page() {
    let mut s = reading(0, 300, 201..=300);
    let sent = send(&mut s, 7);
    let d = s.apply_chat_send_ok(&send_ok(sent, 50), None, Rev(2));
    let gone = DeltaKind::MessageRemoved {
        window: w(),
        key: MessageKey::Local(sent),
    };
    assert_eq!(d, [gone]);
    assert!(s.apply_chat_message(&wire(60), Rev(3)).is_empty());
    assert_eq!(ids(&s), (201..=300).collect::<Vec<_>>());
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    assert_eq!(t.from, id(201));
}

/// The connection came back without a replay and history cannot be read: a
/// message that arrives then does not mark the missed ones read.
#[test]
fn a_live_message_below_a_gap_reads_nothing() {
    let mut s = reading(0, 100, 1..=100);
    assert_eq!(read_to(&s), Some(100));
    s.connection_lost();
    s.frames_lost();
    let t = s.begin_fetch(w()).unwrap();
    s.fail_fetch(t, true);
    assert!(s.is_behind(w()));
    s.apply_chat_message(&wire(141), Rev(2));
    assert_eq!(read_to(&s), Some(100));
    // Nor does scrolling: what was seen ends at the gap.
    assert!(s.seen(c(), id(141)).is_none());
    assert_eq!(read_to(&s), Some(100));

    let t = s.begin_fetch(w()).unwrap();
    assert!(!s.is_behind(w()), "a read runs");
    s.finish_fetch(t, &[page(42..=141, true)], true, true, Rev(3));
    assert!(!s.is_behind(w()));
    assert_eq!(read_to(&s), Some(141));
}

/// The reader wants the present while nothing is connected: the read is owed
/// to the next connection, also in a DM, whose window a resume leaves alone.
#[test]
fn jumping_to_the_present_offline_is_owed() {
    let mut s = reading(0, 300, 201..=300);
    s.owe_present(w());
    assert!(!s.needs_fetch(w()), "it shows the present");
    s.jump_to(w(), id(20));
    let t = s.begin_fetch(w()).unwrap();
    let around = AroundPage {
        messages: (10..=30).map(wire).collect(),
        has_more_before: true,
        has_more_after: true,
    };
    s.finish_around(t, &around, true, Rev(2));
    s.clear_anchor(w());
    s.owe_present(w());
    assert!(s.needs_fetch(w()));
}

/// Paging down from an old message: unsent messages stay below each page.
#[test]
fn unsent_messages_stay_below_a_newer_page() {
    let mut s = reading(0, 300, 201..=300);
    let sent = send(&mut s, 7);
    s.jump_to(w(), id(20));
    let t = s.begin_fetch(w()).unwrap();
    let around = AroundPage {
        messages: (10..=30).map(wire).collect(),
        has_more_before: true,
        has_more_after: true,
    };
    let mut d = s.finish_around(t, &around, true, Rev(2)).deltas;
    for more in [true, false] {
        let (t, edges) = s.begin_page(w(), PageDir::Newer).unwrap();
        d.extend(edges);
        let from = t.from.get() + 1;
        let newer = MessagePage {
            messages: (from..from + 5).map(wire).collect(),
            has_more: more,
        };
        d.extend(s.finish_page(t, Ok(&newer)).deltas);
    }
    let session = SessionId::new(1).unwrap();
    let deltas = d.into_iter().map(|kind| Delta {
        session_id: session,
        rev: Rev(3),
        kind,
    });
    let mut view = DeltaView::default();
    view.apply_group(&DeltaGroup {
        session_id: session,
        rev: Rev(3),
        deltas: deltas.collect(),
    });
    let shown = &view.windows[&w()];
    let mut want: Vec<MessageKey> = (10..=40).map(|n| MessageKey::Server(id(n))).collect();
    want.push(MessageKey::Local(sent));
    assert_eq!(shown.iter().map(|r| r.key).collect::<Vec<_>>(), want);
}

/// The server forgets who confirmed the age gate when the label goes: put
/// back, it asks again.
#[test]
fn a_label_put_back_asks_again() {
    let mut s = reading(0, 100, 1..=100);
    let label = |on: bool| -> ReadyChannel {
        serde_json::from_value(serde_json::json!({
            "id": CH, "name": "general", "type": "text", "position": 0, "nsfw": on
        }))
        .unwrap()
    };
    let gated = |s: &DomainState| s.channels[&c()].needs_age_consent();
    s.apply_channel_upsert(&label(true));
    assert!(gated(&s));
    s.apply_nsfw_ack(c(), true);
    s.apply_channel_upsert(&label(true));
    assert!(!gated(&s));
    s.apply_channel_upsert(&label(false));
    s.apply_channel_upsert(&label(true));
    assert!(gated(&s));
}

/// The newest message was deleted while the reader was deep in history: once
/// they are back at the end, nothing is left to read.
#[test]
fn paging_down_to_a_deleted_newest_message_leaves_no_badge() {
    let mut s = reading(0, 100, 51..=100);
    s.set_read_panes(ReadPanes::default());
    let hint = serde_json::json!({"channel_id": CH, "message_id": 101, "mentions_you": false, "mentions_everyone": false});
    let hint: ActivityEntry = serde_json::from_value(hint).unwrap();
    s.apply_channel_activity(&[hint]);
    assert_eq!(s.unread(c()).unwrap().unread, 1);
    s.jump_to(w(), id(20));
    let t = s.begin_fetch(w()).unwrap();
    let around = AroundPage {
        messages: (10..=30).map(wire).collect(),
        has_more_before: true,
        has_more_after: true,
    };
    s.finish_around(t, &around, true, Rev(2));
    let (t, _) = s.begin_page(w(), PageDir::Newer).unwrap();
    let rest = MessagePage {
        messages: (31..=100).map(wire).collect(),
        has_more: false,
    };
    s.finish_page(t, Ok(&rest));
    s.set_read_panes(ReadPanes {
        reading: [Some(c()), None, None],
        live: [Some(c()), None, None],
    });
    assert_eq!(s.unread(c()).unwrap().unread, 0);
}
