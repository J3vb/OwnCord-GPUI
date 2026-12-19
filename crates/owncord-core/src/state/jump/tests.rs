//! Jump to a message: the reducer side (anchor, read around it, answer).

use super::*;
use crate::state::{Me, PageDir};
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

fn answers(d: &[DeltaKind]) -> Vec<(i64, bool)> {
    d.iter()
        .filter_map(|k| match k {
            DeltaKind::JumpTarget { message, found, .. } => Some((message.get(), *found)),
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
    assert_eq!(s.jump_to(w(), mid(100)), JumpStart::Fetch);
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(t.anchor, Some(mid(100)));
    let out = s.finish_around(t, &around(50..=149, true, true), true, Rev(2));
    assert_eq!(answers(&out.deltas), [(100, true)]);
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
    assert_eq!(s.jump_to(w(), mid(890)), JumpStart::Fetch);
    let t = s.begin_fetch(w()).unwrap();
    // Arrives while the read runs: the window is still at the tail.
    s.apply_chat_message(&wire(1001), Rev(2));
    let out = s.finish_around(t, &around(840..=1000, true, false), true, Rev(3));
    assert_eq!(answers(&out.deltas), [(890, true)]);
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
    assert!(s.fail_around(first).is_none());
    let out = s.finish_around(second, &around(250..=349, true, true), true, Rev(3));
    assert_eq!(answers(&out.deltas), [(300, true)]);
}

#[test]
fn held_rows_answer_at_once_unless_a_revalidation_runs() {
    let mut s = opened();
    let JumpStart::Answered(d) = s.jump_to(w(), mid(950)) else {
        panic!("held rows answer at once");
    };
    assert_eq!(answers(&d), [(950, true)]);
    assert!(!s.has_anchor(w()), "at the tail no anchor is kept");
    s.begin_fetch(w()).unwrap();
    assert_eq!(s.jump_to(w(), mid(950)), JumpStart::Fetch);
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
    assert_eq!(answers(&out.deltas), [(7, true)]);
}

#[test]
fn a_failed_or_empty_read_is_answered_not_found() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    assert_eq!(answers(&s.fail_around(t).unwrap()), [(100, false)]);
    assert!(!s.has_anchor(w()));
    assert_eq!(ids(&s).len(), 100, "the rows stay");

    s.jump_to(w(), mid(100));
    let t = s.begin_fetch(w()).unwrap();
    let out = s.finish_around(t, &around(50..=99, true, true), true, Rev(2));
    assert_eq!(answers(&out.deltas), [(100, false)]);
    assert!(!s.has_anchor(w()));
}

#[test]
fn going_to_the_present_drops_the_jump_and_paging_back_clears_it() {
    let mut s = opened();
    s.jump_to(w(), mid(100));
    assert!(s.clear_anchor(w()));
    assert!(!s.clear_anchor(w()));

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
