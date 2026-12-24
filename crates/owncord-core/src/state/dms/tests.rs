use owncord_proto::payloads::{ChatEdited, ChatMessage, DmSummary};
use owncord_proto::{ChannelId, MessageId};
use serde_json::json;

use super::*;

fn c(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn summary(channel: i64, last: i64, text: &str) -> DmSummary {
    serde_json::from_value(json!({
        "channel_id": channel,
        "recipient": {"id": channel + 100, "username": format!("u{channel}"), "status": "online"},
        "recipients": [{"id": channel + 100, "username": format!("u{channel}"), "status": "online"}],
        "last_message_id": last, "last_message": text, "last_message_at": "2026-12-19T10:00:00Z",
        "unread_count": 1
    }))
    .unwrap()
}

fn message(channel: i64, id: i64, text: &str) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id, "channel_id": channel, "user": {"id": 7, "username": "u7"},
        "content": text, "timestamp": "2026-12-19T11:00:00Z"
    }))
    .unwrap()
}

fn ids(s: &DmState) -> Vec<i64> {
    s.list().iter().map(|r| r.id.get()).collect()
}

#[test]
fn the_list_is_most_recent_first() {
    let mut s = DmState::new();
    let diff = s.replace(&[summary(3, 90, "c"), summary(1, 50, "a"), summary(2, 0, "")]);
    assert_eq!(diff.added.len(), 3);
    assert!(diff.changed);
    assert_eq!(ids(&s), vec![3, 1, 2]);
    // A live message moves a DM to the top.
    assert!(s.message(&message(2, 120, "hello")));
    assert_eq!(ids(&s), vec![2, 3, 1]);
    assert_eq!(s.get(c(2)).unwrap().preview.text(), "hello");
}

/// The server orders a DM without a message by when it was opened: a new
/// group stands on top, and keeps the place the server's list gives it.
#[test]
fn a_dm_without_a_message_stands_where_it_was_opened() {
    let mut s = DmState::new();
    s.replace(&[summary(3, 90, "c"), summary(1, 50, "a")]);
    s.open(&summary(7, 0, ""));
    assert_eq!(ids(&s), vec![7, 3, 1]);
    // Another is opened later, and somebody writes in an old one.
    s.open(&summary(6, 0, ""));
    s.message(&message(1, 95, "back"));
    assert_eq!(ids(&s), vec![1, 6, 7, 3]);

    let list = [
        summary(8, 99, "d"),
        summary(7, 0, ""),
        summary(3, 90, "c"),
        summary(6, 0, ""),
    ];
    assert!(s.replace(&list).changed);
    assert_eq!(ids(&s), vec![8, 7, 3, 6]);
    assert!(!s.replace(&list).changed);
}

/// Only a message that arrives while connected says who wrote it.
#[test]
fn the_author_of_the_last_line_is_kept_while_it_is_the_last() {
    let mut s = DmState::new();
    s.replace(&[summary(1, 50, "a")]);
    let author = |s: &DmState| s.get(c(1)).unwrap().last_author.map(UserId::get);
    assert_eq!(author(&s), None);
    s.message(&message(1, 60, "b"));
    assert_eq!(author(&s), Some(7));
    s.replace(&[summary(1, 60, "b")]);
    s.open(&summary(1, 60, "b"));
    assert_eq!(author(&s), Some(7));
    s.replace(&[summary(1, 61, "c")]);
    assert_eq!(author(&s), None);
}

#[test]
fn a_same_list_replace_keeps_rows_and_reports_no_change() {
    let mut s = DmState::new();
    s.replace(&[summary(1, 50, "a")]);
    let before = Arc::clone(s.get(c(1)).unwrap());
    let diff = s.replace(&[summary(1, 50, "a")]);
    assert_eq!(diff, DmDiff::default());
    assert!(Arc::ptr_eq(&before, s.get(c(1)).unwrap()));
    let diff = s.replace(&[]);
    assert_eq!(diff.removed, vec![c(1)]);
}

#[test]
fn an_open_summary_older_than_a_live_message_keeps_the_newer_line() {
    let mut s = DmState::new();
    s.replace(&[summary(1, 50, "a")]);
    s.message(&message(1, 60, "newer"));
    // A membership change sends the summary built before the message.
    assert_eq!(s.open(&summary(1, 50, "a")), (false, false));
    assert_eq!(s.get(c(1)).unwrap().last_message, MessageId::new(60));
    assert_eq!(s.get(c(1)).unwrap().preview.text(), "newer");
    assert_eq!(s.open(&summary(4, 0, "")), (true, true));
    assert!(s.close(c(4)));
    assert!(!s.close(c(4)));
}

#[test]
fn old_or_foreign_messages_and_edits_change_nothing() {
    let mut s = DmState::new();
    s.replace(&[summary(1, 50, "a")]);
    assert!(!s.message(&message(1, 40, "older")));
    assert!(!s.message(&message(9, 70, "not a dm")));
    let edit = |id: i64, text: &str| -> ChatEdited {
        serde_json::from_value(json!({"message_id": id, "channel_id": 1, "content": text})).unwrap()
    };
    assert!(!s.edited(&edit(40, "x")));
    assert!(s.edited(&edit(50, "fixed")));
    assert_eq!(s.get(c(1)).unwrap().preview.text(), "fixed");
}

#[test]
fn a_long_last_line_keeps_its_spoiler_closed() {
    let mut s = DmState::new();
    let long = format!("it ends with ||{}||", "x".repeat(400));
    s.replace(&[summary(1, 50, &long)]);
    assert_eq!(s.get(c(1)).unwrap().preview.spoiler_count(), 1);
}
