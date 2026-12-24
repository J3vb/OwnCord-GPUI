//! Jump to a message: the reducer side (anchor, read around it, answer).

use super::*;
use crate::delta::JumpLanding::{Failed, Found, Gone};
use crate::state::{Me, PageDir, PageOutcome};
use owncord_proto::payloads::{ChatMessage, MessagePage};
use owncord_proto::{ChannelId, UserId};

const CH: i64 = 5;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn mid(n: i64) -> MessageId {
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

fn around(ids: impl IntoIterator<Item = i64>, before: bool, after: bool) -> AroundPage {
    AroundPage {
        messages: ids.into_iter().map(wire).collect(),
        has_more_before: before,
        has_more_after: after,
    }
}

fn ids(s: &DomainState) -> Vec<i64> {
    s.window(w())
        .unwrap()
        .rows()
        .filter_map(|r| r.server_id().map(MessageId::get))
        .collect()
}

fn answers(d: &[DeltaKind]) -> Vec<(i64, JumpLanding)> {
    d.iter()
        .filter_map(|k| match k {
            DeltaKind::JumpTarget {
                message, landing, ..
            } => Some((message.get(), *landing)),
            _ => None,
        })
        .collect()
}

/// A window at the live tail holding ids 901..=1000.
fn opened() -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let p = MessagePage {
        messages: (901..=1000).rev().map(wire).collect(),
        has_more: true,
    };
    s.finish_fetch(t, &[p], true, true, Rev(1));
    s
}

#[test]
fn a_read_around_detaches_and_live_rows_are_held() {
    let mut s = opened();
    assert_eq!(s.jump_to(w(), mid(100)), JumpStart::Fetch(Vec::new()));
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.anchor, Some(mid(100)));
    let out = s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    assert_eq!(answers(&out.deltas), [(100, Found)]);
    assert_eq!(ids(&s), (50..=149).collect::<Vec<_>>());
    assert!(s.is_detached(w()));
    assert!(s.has_anchor(w()));
    // A live message is held, and a later read around the anchor (a
    // reconnect) is not announced again.
    s.apply_chat_message(&wire(1001), Rev(3));
    assert!(!ids(&s).contains(&1001));
    let t = s.begin_fetch(w()).unwrap();
    let out = s.finish_around(t, &around(50..=149, true, true), true, Rev(4));
    assert!(answers(&out.deltas).is_empty());
}

#[test]
fn a_read_that_reaches_the_tail_keeps_newer_live_rows_and_drops_the_anchor() {
    let mut s = opened();
    assert_eq!(s.jump_to(w(), mid(890)), JumpStart::Fetch(Vec::new()));
    let t = s.begin_fetch(w()).unwrap();
    // Arrives while the read runs: the window is still at the tail.
    s.apply_chat_message(&wire(1001), Rev(2));
    let out = s.finish_around(t, &around(840..=1000, true, false), true, Rev(3));
    assert_eq!(answers(&out.deltas), [(890, Found)]);
    assert!(!out.revalidate);
    assert_eq!(ids(&s), (840..=1001).collect::<Vec<_>>());
    assert!(!s.is_detached(w()));
    assert!(!s.has_anchor(w()));
}

#[test]
fn a_superseded_read_is_dropped() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let first = s.begin_fetch(w()).unwrap();
    s.jump_to(w(), mid(300));
    let second = s.begin_fetch(w()).unwrap();
    let late = s.finish_around(first, &around(50..=149, true, true), true, Rev(2));
    assert!(late.deltas.is_empty());
    assert!(s.fail_around(first, false).is_none());
    let out = s.finish_around(second, &around(250..=349, true, true), true, Rev(3));
    assert_eq!(answers(&out.deltas), [(300, Found)]);
}

#[test]
fn held_rows_answer_at_once_unless_a_revalidation_runs() {
    let mut s = opened();
    let JumpStart::Answered(d) = s.jump_to(w(), mid(950)) else {
        panic!("held rows answer at once");
    };
    assert_eq!(answers(&d), [(950, Found)]);
    assert!(!s.has_anchor(w()), "at the tail no anchor is kept");
    s.begin_fetch(w()).unwrap();
    assert_eq!(s.jump_to(w(), mid(950)), JumpStart::Fetch(Vec::new()));
}

#[test]
fn a_jump_to_a_closed_window_waits_for_it_to_open() {
    let mut s = DomainState::new();
    assert_eq!(s.jump_to(w(), mid(7)), JumpStart::Pending);
    assert!(s.has_anchor(w()));
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.anchor, Some(mid(7)));
    let out = s.finish_around(t, &around(1..=20, false, false), true, Rev(1));
    assert_eq!(answers(&out.deltas), [(7, Found)]);
}

#[test]
fn a_failed_read_and_a_missing_message_are_told_apart() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(answers(&s.fail_around(t, false).unwrap()), [(100, Failed)]);
    assert!(!s.has_anchor(w()));
    assert_eq!(ids(&s).len(), 100, "the rows stay");

    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    let out = s.finish_around(t, &around(50..=99, true, true), true, Rev(2));
    assert_eq!(answers(&out.deltas), [(100, Gone)]);
    assert!(!s.has_anchor(w()));

    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(answers(&s.fail_around(t, true).unwrap()), [(100, Gone)]);
}

#[test]
fn going_to_the_present_drops_the_jump_and_paging_back_clears_it() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    assert!(s.clear_anchor(w()).is_some());
    assert!(s.clear_anchor(w()).is_none());

    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    let (pt, _) = s.begin_page(w(), PageDir::Newer).unwrap();
    let p = MessagePage {
        messages: (150..=1000).map(wire).collect(),
        has_more: false,
    };
    s.finish_page(pt, Ok(&p));
    assert!(!s.is_detached(w()));
    assert!(!s.has_anchor(w()));
}

/// A second jump made while the first read is in flight and no new read
/// can start (offline): the first reply is dropped, and the reconnect reads
/// around the second message.
#[test]
fn a_reply_to_an_older_jump_is_dropped_offline() {
    let mut s = opened();
    assert!(matches!(s.jump_to(w(), mid(100)), JumpStart::Fetch(_)));
    let t = s.begin_fetch(w()).unwrap();
    assert!(matches!(s.jump_to(w(), mid(300)), JumpStart::Fetch(_)));
    let out = s.finish_around(t, &around(50..=149, true, true), false, Rev(2));
    assert!(out.deltas.is_empty(), "{:?}", answers(&out.deltas));
    let again = s.begin_fetch(w()).unwrap();
    assert_eq!(again.anchor, Some(mid(300)));
}

/// Jump to present while the read around the jump is in flight (offline):
/// the reply no longer replaces the rows or brings the anchor back.
#[test]
fn going_to_the_present_drops_the_read_around_the_jump() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    assert!(s.clear_anchor(w()).is_some());
    let out = s.finish_around(t, &around(50..=149, true, true), false, Rev(2));
    assert!(out.deltas.is_empty());
    assert!(!s.has_anchor(w()));
    assert!(s.fail_around(t, false).is_none());
}

/// A newer page in flight when a jump is made offline is dropped, so it
/// cannot reattach the window and lose the jump; its edge stops loading.
#[test]
fn a_jump_drops_a_page_in_flight() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    let (pt, _) = s.begin_page(w(), PageDir::Newer).unwrap();
    let JumpStart::Fetch(d) = s.jump_to(w(), mid(5)) else {
        panic!("the window does not hold the message");
    };
    assert!(
        d.iter().any(|k| matches!(
            k,
            DeltaKind::HistoryChanged {
                newer: HistoryEdge::More,
                ..
            }
        )),
        "{d:?}"
    );
    let p = MessagePage {
        messages: (150..=160).map(wire).collect(),
        has_more: false,
    };
    assert_eq!(s.finish_page(pt, Ok(&p)), PageOutcome::default());
    assert!(s.has_anchor(w()));
    assert_eq!(s.begin_fetch(w()).unwrap().anchor, Some(mid(5)));
}

/// A held message is read around again while a page is in flight: the page
/// could evict it once it lands.
#[test]
fn a_page_in_flight_sends_a_held_message_through_a_read() {
    let mut s = opened();
    s.begin_page(w(), PageDir::Older).unwrap();
    let JumpStart::Fetch(d) = s.jump_to(w(), mid(950)) else {
        panic!("the page could evict the message");
    };
    assert!(
        d.iter().any(|k| matches!(
            k,
            DeltaKind::HistoryChanged {
                older: HistoryEdge::More,
                ..
            }
        )),
        "{d:?}"
    );
}

#[test]
fn the_rows_read_around_a_target_show_their_thread_chip() {
    let mut s = opened();
    let thread = serde_json::from_value(serde_json::json!({
        "id": 91, "parent_id": CH, "name": "t", "owner_id": 1,
        "starter_message_id": 100, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": 0,
        "last_message_at": null, "created_at": "2026-12-19T00:00:00Z"
    }))
    .unwrap();
    s.apply_thread_created(&thread);
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    let row = s
        .window(w())
        .unwrap()
        .rows()
        .find(|r| r.server_id() == Some(mid(100)))
        .unwrap();
    assert_eq!(row.thread, ChannelId::new(91));
}

/// The server's clock can be off from this device's: a poll read around a
/// target ends at the same moment here as one read in a page.
#[test]
fn a_poll_read_around_a_target_ends_on_this_devices_clock() {
    let poll = serde_json::json!({
        "question": "Lunch?", "answers": [{"answer_id": 1, "text": "yes", "emoji": null}],
        "expires_at": "2026-12-16T01:00:00Z", "ended": false,
        "results": {
            "version": 1, "total_voters": 0, "me": [],
            "counts": [{"answer_id": 1, "count": 0}]
        }
    });
    let ends = |offset| {
        let mut s = opened();
        s.clock_offset_ms = offset;
        s.jump_to(w(), mid(100));
        let t = s.begin_fetch(w()).unwrap();
        let mut messages: Vec<_> = (50..=149).map(wire).collect();
        messages[50].poll = Some(serde_json::from_value(poll.clone()).unwrap());
        let page = AroundPage {
            messages: messages.into_iter().collect(),
            has_more_before: true,
            has_more_after: true,
        };
        s.finish_around(t, &page, true, Rev(2));
        let win = s.window(w()).unwrap();
        let row = win.rows().find(|r| r.poll.is_some()).unwrap();
        row.poll.as_ref().unwrap().expires_at_ms.unwrap()
    };
    assert_eq!(ends(0) - ends(60_000), 60_000);
}

/// Old history is left with the visit: the channel opens at its newest
/// messages again. Edge case: a jump sent just before the reader left and
/// came back is still owed.
#[test]
fn a_channel_left_in_old_history_opens_at_the_newest_messages() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    let left = s.mark_stale(w(), &[]);
    let unloaded =
        |k: &DeltaKind| matches!(k, DeltaKind::MessagesUnloaded { keys, .. } if keys.len() == 100);
    assert!(left.iter().any(unloaded), "the view lets go of them too");
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.anchor, None);

    let mut s = opened();
    s.jump_to(w(), mid(100));
    s.mark_stale(w(), &[]);
    s.open_window(w(), false);
    assert_eq!(s.begin_fetch(w()).unwrap().anchor, Some(mid(100)));
}
