//! Windows that may miss messages: nothing past the gap counts as read, no
//! row goes where it would hide one, and unsent messages stay at the end.

use owncord_proto::SessionId;
use owncord_proto::payloads::{ActivityEntry, AroundPage, ChatBulkDeleted};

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

/// A channel left with 91 to 100 loaded missed 101 to 150: a later message
/// alone does not go below them, whether replayed or live, and still counts.
/// What it holds takes a replayed row's newer text.
#[test]
fn a_hidden_window_takes_no_row_past_what_it_missed() {
    for replayed in [true, false] {
        let mut s = reading(0, 100, 91..=100);
        s.mark_stale(w(), &[]);
        s.set_read_panes(ReadPanes::default());
        let missed: Vec<ActivityEntry> = (101..=150)
            .map(|n| ActivityEntry {
                channel_id: c(),
                message_id: id(n),
                author_id: Some(UserId::new(2).unwrap()),
                mentions_you: false,
                mentions_everyone: false,
            })
            .collect();
        s.apply_channel_activity(&missed);
        let hidden = Arrival {
            replayed,
            hidden: true,
        };
        s.apply_message(&wire(151), hidden, Rev(2));
        assert_eq!(ids(&s), (91..=100).collect::<Vec<_>>());
        assert_eq!(s.unread(c()).unwrap().unread, 51);
        let mut edited = wire(100);
        edited.content = "again".into();
        let d = s.apply_message(&edited, hidden, Rev(3));
        assert!(matches!(d[..], [DeltaKind::MessageReplaced { .. }]));

        // Opened: the read brings them all at once.
        let t = s.begin_fetch(w()).unwrap();
        s.finish_fetch(t, &[page(91..=151, true)], true, true, Rev(4));
        assert_eq!(ids(&s), (91..=151).collect::<Vec<_>>());
    }
}

/// Edge case: the reader sent a message and left the channel. Its live row
/// takes the echo's place there; a replayed one only takes the echo away.
#[test]
fn a_message_sent_before_leaving_stays() {
    for (replayed, held) in [(false, 101), (true, 100)] {
        let mut s = reading(0, 100, 91..=100);
        let sent = send(&mut s, 7);
        s.mark_stale(w(), &[]);
        let mut mine = wire(101);
        mine.user.id = UserId::new(1).unwrap();
        mine.client_message_id = Some(sent);
        let hidden = Arrival {
            replayed,
            hidden: true,
        };
        let d = s.apply_message(&mine, hidden, Rev(2));
        let gone = matches!(d[0], DeltaKind::MessageRemoved { .. });
        assert_eq!(gone, replayed);
        assert_eq!(ids(&s), (91..=held).collect::<Vec<_>>());
        let me = UserId::new(1).unwrap();
        assert!(s.outbox().echoes_for(c(), me, &Arc::from("me")).is_empty());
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

/// A sticker taken off the server leaves the loaded messages at once, and
/// they keep its name.
#[test]
fn a_deleted_sticker_leaves_the_loaded_messages() {
    let stickers = |ids: &[i64]| -> Vec<owncord_proto::payloads::WireSticker> {
        let one = |id: &i64| {
            serde_json::json!({
                "id": id, "name": "Wave", "url": format!("/api/v1/stickers/{id}/image")
            })
        };
        let list: Vec<_> = ids.iter().map(one).collect();
        serde_json::from_value(list.into()).unwrap()
    };
    let mut s = reading(0, 3, 1..=1);
    s.apply_sticker_update(&stickers(&[7, 8]));
    for (n, sticker) in [(4, 7), (5, 8)] {
        let mut message = wire(n);
        message.sticker = Some(owncord_proto::payloads::MessageSticker {
            id: Some(sticker),
            name: "Wave".into(),
        });
        s.apply_chat_message(&message, Rev(2));
    }
    let d = s.apply_sticker_update(&stickers(&[8]));
    let [
        DeltaKind::StickersChanged { .. },
        DeltaKind::MessageReplaced { row, .. },
    ] = &d[..]
    else {
        panic!("{d:?}")
    };
    let sticker = row.sticker.as_ref().unwrap();
    assert_eq!((row.server_id(), sticker.id), (Some(id(4)), None));
    assert_eq!(sticker.name, "Wave");
}

/// An own message is confirmed while the first read runs, and the messages
/// before it come after: they are not placed. The read was answered before
/// all of them, so the window is read again from what it knows, and its
/// start is not taken for the start of the conversation.
#[test]
fn messages_behind_a_first_send_are_read_again() {
    let nothing = MessagePage {
        messages: Vec::new().into(),
        has_more: false,
    };
    for (first, from) in [(nothing, None), (page(1..=2, false), Some(2))] {
        let mut s = DomainState::new();
        s.set_me(Me {
            id: UserId::new(1).unwrap(),
            name: Arc::from("me"),
        });
        s.open_window(w(), false);
        let t = s.begin_fetch(w()).unwrap();
        let sent = send(&mut s, 3);
        s.apply_chat_send_ok(&send_ok(sent, 5), None, Rev(1));
        s.apply_chat_message(&wire(3), Rev(2));
        s.apply_chat_message(&wire(4), Rev(3));
        assert_eq!(ids(&s), [5]);
        s.finish_fetch(t, &[first], true, true, Rev(4));
        let older = s.history_edges(w()).unwrap().0;
        assert_eq!(older == HistoryEdge::End, from.is_some());
        assert_eq!(s.take_behind(w()), from.is_some());
        if let Some(from) = from {
            let t = s.begin_fetch(w()).unwrap();
            assert_eq!(t.gap_from, Some(id(from)));
            s.finish_fetch(t, &[page(1..=5, false)], true, true, Rev(5));
            assert_eq!(ids(&s), [1, 2, 3, 4, 5]);
        }
    }
}

/// A purge takes every row there is: nothing is left for a page to start
/// at, so the window is read again, once.
#[test]
fn a_window_emptied_by_a_purge_is_read_again() {
    let mut s = reading(0, 300, 201..=300);
    let purge = |ids: std::ops::RangeInclusive<i64>| ChatBulkDeleted {
        channel_id: c(),
        ids: ids.rev().map(id).collect(),
    };
    s.apply_chat_bulk_deleted(&purge(202..=300));
    assert!(!s.take_behind(w()), "a row is left");
    s.apply_chat_bulk_deleted(&purge(201..=201));
    assert!(s.begin_page(w(), PageDir::Older).is_none());
    assert!(s.take_behind(w()));
    assert!(!s.take_behind(w()));
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page(101..=200, true)], true, true, Rev(2));
    assert_eq!(ids(&s), (101..=200).collect::<Vec<_>>());

    // The whole conversation: there is nothing to read.
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page(199..=200, false)], true, true, Rev(3));
    s.apply_chat_bulk_deleted(&purge(199..=200));
    assert!(ids(&s).is_empty() && !s.take_behind(w()));
}

/// The newest page of a short conversation is all of it: a row it does not
/// list was deleted.
#[test]
fn a_page_with_nothing_above_it_replaces_the_rows_above_it() {
    let mut s = reading(0, 4, 1..=4);
    let t = s.begin_fetch(w()).unwrap();
    s.finish_fetch(t, &[page(4..=4, false)], true, true, Rev(2));
    assert_eq!(ids(&s), [4]);
    assert_eq!(s.history_edges(w()).unwrap().0, HistoryEdge::End);
}

/// What comes for a conversation on screen that is still being read counts
/// until the read lands: the reader may leave before that.
#[test]
fn nothing_counts_as_read_before_the_window_is_whole() {
    let mut s = reading(0, 4, 1..=4);
    let gone = ReadPanes::default();
    let counts = |s: &DomainState| {
        let u = s.unread(c()).unwrap();
        (u.unread, u.mentions)
    };
    for lands in [false, true] {
        s.frames_lost();
        let t = s.begin_fetch(w()).unwrap();
        let next = if lands { 6 } else { 5 };
        s.apply_chat_message(&wire(next), Rev(2));
        s.apply_mention_count(c(), 1);
        assert_eq!(counts(&s), (1, 1));
        if lands {
            s.finish_fetch(t, &[page(1..=6, false)], true, true, Rev(3));
        }
        s.set_read_panes(gone);
        assert_eq!(counts(&s), if lands { (0, 0) } else { (1, 1) });
        let state = serde_json::json!({"channel_id": CH, "last_read_message_id": next, "unread_count": 0, "mention_count": 0});
        s.apply_read_state(&serde_json::from_value(state).unwrap());
        s.set_read_panes(ReadPanes {
            reading: [Some(c()), None, None],
            live: [Some(c()), None, None],
        });
    }
}
