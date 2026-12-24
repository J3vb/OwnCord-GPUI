//! Revalidating open windows, and the resident cap.

use super::common::{msg, state};
use super::*;

#[test]
fn fetch_removes_rows_deleted_while_stale_and_keeps_deletes_seen_during_fetch() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    for id in [1, 2, 3] {
        s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
    }
    let ticket = s.begin_fetch(w).unwrap();
    // Deleted live while the fetch was in flight.
    s.apply_chat_deleted(&ChatDeleted {
        message_id: MessageId::new(3).unwrap(),
        channel_id: w.0,
    });
    // The page (fetched before the delete) lists 1 and 3 and a new 4;
    // 2 was deleted while the window was stale.
    let page = MessagePage {
        messages: vec![
            msg(1, 5, 2, "x", None),
            msg(3, 5, 2, "x", None),
            msg(4, 5, 2, "x", None),
        ]
        .into(),
        has_more: false,
    };
    let d = s.finish_fetch(ticket, &[page], true, true, Rev(5));
    let DeltaKind::WindowSnapshot { rows, stale, .. } = &d[0] else {
        panic!("expected a snapshot");
    };
    let ids: Vec<i64> = rows
        .iter()
        .filter_map(|r| r.server_id())
        .map(MessageId::get)
        .collect();
    assert_eq!(ids, vec![1, 4]);
    assert!(!stale);
    // A result for an old generation is dropped.
    assert!(s.finish_fetch(ticket, &[], true, true, Rev(6)).is_empty());
}

#[test]
fn a_second_read_says_nothing_unless_it_brings_something() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    s.open_window(w, false);
    let page = |ids: &[i64]| MessagePage {
        messages: ids
            .iter()
            .map(|i| msg(*i, 5, 2, "x", None))
            .collect::<Vec<_>>()
            .into(),
        has_more: false,
    };
    let read = |s: &mut DomainState, ids: &[i64], repeat: bool| {
        let mut ticket = s.begin_fetch(w).unwrap();
        ticket.repeat = repeat;
        s.finish_fetch(ticket, &[page(ids)], true, true, Rev(2))
            .iter()
            .any(|d| matches!(d, DeltaKind::WindowSnapshot { .. }))
    };
    assert!(read(&mut s, &[1], false));
    assert!(!read(&mut s, &[1], true));
    assert!(read(&mut s, &[1, 2], true));
}

#[test]
fn a_fetch_from_before_a_thread_change_keeps_the_live_link() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    let thread: owncord_proto::payloads::ThreadInfo = serde_json::from_value(serde_json::json!({
        "id": 91, "parent_id": 5, "name": "t", "owner_id": 2,
        "starter_message_id": 1, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": 0,
        "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
    }))
    .unwrap();
    let mut started = msg(1, 5, 2, "x", None);
    started.thread = Some(thread.clone());
    s.apply_chat_message(&msg(1, 5, 2, "x", None), Rev(1));
    s.apply_chat_message(&msg(2, 5, 2, "y", None), Rev(1));
    let link = |s: &DomainState, id: i64| {
        s.window(w)
            .unwrap()
            .rows()
            .find(|r| r.server_id() == MessageId::new(id))
            .and_then(|r| r.thread)
    };

    // The page was read before the thread was made: the row links.
    let ticket = s.begin_fetch(w).unwrap();
    s.apply_thread_created(&thread);
    let page = MessagePage {
        messages: vec![msg(1, 5, 2, "x", None), msg(2, 5, 2, "y", None)].into(),
        has_more: false,
    };
    s.finish_fetch(ticket, &[page], true, true, Rev(2));
    assert_eq!(link(&s, 1), ChannelId::new(91));

    // The page was read before the thread was deleted: no link comes back.
    let ticket = s.begin_fetch(w).unwrap();
    s.apply_thread_deleted(&owncord_proto::payloads::ThreadDeleted {
        channel_id: w.0,
        thread_id: ChannelId::new(91).unwrap(),
    });
    let page = MessagePage {
        messages: vec![started, msg(2, 5, 2, "y", None)].into(),
        has_more: false,
    };
    s.finish_fetch(ticket, &[page], true, true, Rev(3));
    assert_eq!(link(&s, 1), None);
    assert!(s.threads().get(ChannelId::new(91).unwrap()).is_none());
}

#[test]
fn a_thread_its_starter_no_longer_carries_is_forgotten() {
    let mut s = state();
    let thread = serde_json::from_value(serde_json::json!({
        "id": 91, "parent_id": 5, "name": "t", "owner_id": 1,
        "starter_message_id": 1, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": 0,
        "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
    }))
    .unwrap();
    let before = s.threads().mark();
    s.apply_thread_created(&thread);
    // A page read before the thread was made knows nothing about it.
    s.forget_threads(&[msg(1, 5, 2, "x", None)], before);
    assert!(s.threads().get(ChannelId::new(91).unwrap()).is_some());
    let after = s.threads().mark();
    s.forget_threads(&[msg(1, 5, 2, "x", None)], after);
    assert!(s.threads().get(ChannelId::new(91).unwrap()).is_none());
}

/// A revalidation that lands after the live row keeps the row's
/// `client_message_id`, which REST rows do not carry.
#[test]
fn a_fetch_after_the_live_row_keeps_its_client_message_id() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    let id = s
        .outbox_mut()
        .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
        .unwrap();
    let ticket = s.begin_fetch(w).unwrap();
    s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(2));
    let page = MessagePage {
        messages: vec![msg(20, 5, 1, "hello", None)].into(),
        has_more: false,
    };
    s.finish_fetch(ticket, &[page], true, true, Rev(3));
    let row = s.window(w).unwrap().rows().next().unwrap().clone();
    assert_eq!(row.client_message_id, Some(id));
}

/// Pages that do not reach the resident rows replace the window up to
/// the newest fetched row; a row delivered live during the fetch stays.
#[test]
fn a_fetch_that_leaves_a_gap_replaces_the_window() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    for id in [1, 2, 3] {
        s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
    }
    let ticket = s.begin_fetch(w).unwrap();
    s.apply_chat_message(&msg(950, 5, 2, "live", None), Rev(1));
    let page = MessagePage {
        messages: vec![msg(900, 5, 2, "x", None), msg(901, 5, 2, "x", None)].into(),
        has_more: true,
    };
    s.finish_fetch(ticket, &[page], false, true, Rev(2));
    let ids: Vec<i64> = s
        .window(w)
        .unwrap()
        .rows()
        .filter_map(|r| r.server_id())
        .map(MessageId::get)
        .collect();
    assert_eq!(ids, vec![900, 901, 950]);
}

#[test]
fn resident_cap_evicts_oldest() {
    let mut s = state();
    for id in 1..=i64::try_from(RESIDENT_ROWS).unwrap() + 3 {
        s.apply_chat_message(&msg(id, 5, 2, "x", None), Rev(1));
    }
    let w = WindowKey(ChannelId::new(5).unwrap());
    assert_eq!(s.window(w).unwrap().rows().count(), RESIDENT_ROWS);
}
