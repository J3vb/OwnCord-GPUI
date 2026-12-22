use owncord_proto::payloads::{DmRequest, DmRequestItem};
use serde_json::json;

use super::*;

fn r(n: i64) -> DmRequestId {
    DmRequestId::new(n).unwrap()
}

fn item(id: i64, text: &str) -> DmRequestItem {
    serde_json::from_value(json!({
        "id": id, "channel_id": id + 100,
        "sender": {"id": id + 10, "username": format!("s{id}"), "avatar": "https://x.invalid/a.png"},
        "preview": {"message_id": id + 1000, "content": text, "timestamp": "2026-12-19T10:00:00Z"},
        "created_at": "2026-12-19T10:00:00Z"
    }))
    .unwrap()
}

fn frame(id: i64, state: &str) -> DmRequest {
    serde_json::from_value(json!({
        "id": id, "state": state, "channel_id": id + 100,
        "sender": {"id": id + 10, "username": format!("s{id}")},
        "preview": if state == "pending" { json!({"message_id": id + 1000, "content": "hi"}) } else { json!(null) },
        "created_at": "2026-12-19T10:00:00Z",
        "decided_at": if state == "pending" { json!(null) } else { json!("2026-12-19T11:00:00Z") }
    }))
    .unwrap()
}

fn ids(s: &RequestState) -> Vec<i64> {
    s.list().iter().map(|x| x.id.get()).collect()
}

#[test]
fn a_read_fills_the_list_newest_first_and_drops_the_avatar() {
    let mut s = RequestState::new();
    let read = s.begin_read();
    assert!(s.apply_list(read, &[item(2, "b"), item(5, "e"), item(3, "c")]));
    assert_eq!(ids(&s), vec![5, 3, 2]);
    let row = s.get(r(5)).unwrap();
    assert_eq!(&*row.sender.username, "s5");
    assert_eq!(row.channel.get(), 105);
    assert_eq!(row.preview.as_ref().unwrap().content.text(), "e");
    // The row has nowhere to keep the avatar URL.
    assert!(!format!("{row:?}").contains("x.invalid"));
}

#[test]
fn a_frame_adds_a_pending_request_and_any_other_state_removes_it() {
    let mut s = RequestState::new();
    assert!(s.apply_frame(&frame(1, "pending")));
    assert!(
        !s.apply_frame(&frame(1, "pending")),
        "same frame, no change"
    );
    assert_eq!(ids(&s), vec![1]);
    for state in ["accepted", "ignored", "deleted", "blocked", "snoozed"] {
        s.apply_frame(&frame(2, "pending"));
        assert!(s.apply_frame(&frame(2, state)), "{state} removes the row");
        assert_eq!(ids(&s), vec![1]);
    }
}

#[test]
fn a_refresh_without_text_keeps_the_held_message() {
    let mut s = RequestState::new();
    s.apply_frame(&frame(1, "pending"));
    let mut again = frame(1, "pending");
    again.preview = None;
    s.apply_frame(&again);
    assert!(s.get(r(1)).unwrap().preview.is_some());
}

/// The read is a snapshot from before the frame: it must not bring back a
/// request the frame removed, nor drop one the frame added.
#[test]
fn a_read_begun_before_a_frame_does_not_undo_it() {
    let mut s = RequestState::new();
    let seed = s.begin_read();
    s.apply_list(seed, &[item(1, "a")]);

    let read = s.begin_read();
    s.apply_frame(&frame(1, "ignored"));
    s.apply_frame(&frame(2, "pending"));
    // The snapshot still holds 1 and knows nothing of 2.
    s.apply_list(read, &[item(1, "a")]);
    assert_eq!(ids(&s), vec![2]);
}

/// A request the server no longer lists is dropped when no frame
/// touched it since the read began.
#[test]
fn a_read_removes_what_the_server_no_longer_lists() {
    let mut s = RequestState::new();
    s.apply_frame(&frame(1, "pending"));
    s.apply_frame(&frame(2, "pending"));
    let read = s.begin_read();
    assert!(s.apply_list(read, &[item(2, "b")]));
    assert_eq!(ids(&s), vec![2]);
}

/// Edge case: a read from before a reconnect lands after the reconnect's
/// own read and must not undo it.
#[test]
fn only_the_newest_read_lands() {
    let mut s = RequestState::new();
    s.apply_frame(&frame(1, "pending"));
    let old = s.begin_read();
    let new = s.begin_read();
    assert!(s.apply_list(new, &[]), "the newer read removes the row");
    assert!(!s.apply_list(old, &[item(1, "stale")]));
    assert!(s.is_empty());
}

#[test]
fn a_decision_removes_the_request_and_outranks_a_read_begun_before() {
    let mut s = RequestState::new();
    let seed = s.begin_read();
    s.apply_list(seed, &[item(1, "a"), item(2, "b")]);
    let read = s.begin_read();
    assert!(s.apply_decided(r(1)));
    assert!(!s.apply_decided(r(1)), "a second answer changes nothing");
    s.apply_list(read, &[item(1, "a"), item(2, "b")]);
    assert_eq!(ids(&s), vec![2]);
}

#[test]
fn marks_do_not_pile_up_once_a_read_has_seen_them() {
    let mut s = RequestState::new();
    for n in 1..=50 {
        s.apply_frame(&frame(n, "pending"));
        s.apply_frame(&frame(n, "ignored"));
    }
    let read = s.begin_read();
    s.apply_list(read, &[]);
    assert!(s.touched.is_empty());
}

#[test]
fn an_unchanged_read_changes_nothing_and_keeps_the_rows() {
    let mut s = RequestState::new();
    let a = s.begin_read();
    s.apply_list(a, &[item(1, "a")]);
    let held = Arc::clone(s.get(r(1)).unwrap());
    let b = s.begin_read();
    assert!(!s.apply_list(b, &[item(1, "a")]));
    assert!(Arc::ptr_eq(&held, s.get(r(1)).unwrap()));
}
