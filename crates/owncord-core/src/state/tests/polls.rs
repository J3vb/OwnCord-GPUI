//! Poll votes against pages and revalidations in flight.

use super::*;
use crate::delta::Rev;
use crate::delta::WindowKey;
use crate::state::{Me, PageDir};
use owncord_proto::MessageId;
use owncord_proto::payloads::{ChatMessage, MessagePage};
use owncord_proto::payloads::{PollUpdate, PollVoteOk};
use owncord_proto::{ChannelId, UserId};
use serde_json::json;
use std::sync::Arc;

const CH: i64 = 5;
const ME: i64 = 1;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn mid(id: i64) -> MessageId {
    MessageId::new(id).unwrap()
}

/// A poll of two answers at `version`, with `counts` and the viewer's
/// own answers.
fn wire(id: i64, version: u64, counts: [u64; 2], me: &[i64]) -> ChatMessage {
    serde_json::from_value(json!({
        "id": id, "channel_id": CH, "user": {"id": 2, "username": "u2"},
        "content": "📊 Lunch?", "timestamp": "2026-12-16T00:00:00Z",
        "poll": {
            "question": "Lunch?",
            "answers": [{"answer_id": 1, "text": "a"}, {"answer_id": 2, "text": "b"}],
            "expires_at": "2099-01-01T00:00:00Z",
            "results": {
                "version": version, "total_voters": counts[0] + counts[1], "me": me,
                "counts": [{"answer_id": 1, "count": counts[0]},
                           {"answer_id": 2, "count": counts[1]}]
            }
        }
    }))
    .unwrap()
}

fn page(messages: Vec<ChatMessage>, more: bool) -> MessagePage {
    MessagePage {
        messages: messages.into(),
        has_more: more,
    }
}

fn update(id: i64, version: u64, counts: [u64; 2], by: i64, picks: &[i64]) -> PollUpdate {
    serde_json::from_value(json!({
        "channel_id": CH, "message_id": id, "version": version,
        "total_voters": counts[0] + counts[1], "ended": false,
        "counts": [{"answer_id": 1, "count": counts[0]}, {"answer_id": 2, "count": counts[1]}],
        "user_id": by, "answer_ids": picks
    }))
    .unwrap()
}

/// The window with poll 100 loaded and older messages above it.
fn opened() -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(ME).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let p = page(vec![wire(100, 0, [0, 0], &[])], true);
    s.finish_fetch(t, &[p], true, true, Rev(1));
    s
}

fn poll(s: &DomainState, id: i64) -> (Vec<u64>, Vec<i64>) {
    let row = s.window(w()).unwrap().rows.get(&mid(id)).cloned().unwrap();
    let p = row.poll.clone().unwrap();
    (
        p.answers.iter().map(|a| a.count).collect(),
        p.answers.iter().filter(|a| a.mine).map(|a| a.id).collect(),
    )
}

#[test]
fn a_vote_while_a_page_is_read_is_not_lost() {
    let mut s = opened();
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    assert!(
        s.apply_poll_update(&update(50, 1, [0, 1], ME, &[2]))
            .is_empty(),
        "poll 50 is not loaded"
    );
    s.finish_page(t, Ok(&page(vec![wire(50, 0, [0, 0], &[])], false)));
    assert_eq!(poll(&s, 50), (vec![0, 1], vec![2]));
}

#[test]
fn a_replayed_creation_frame_resets_no_votes() {
    let mut s = opened();
    let ok = PollVoteOk {
        message_id: mid(100),
        version: 1,
        answer_ids: vec![1],
    };
    assert_eq!(s.apply_poll_vote_ok(&ok).len(), 1);
    assert_eq!(poll(&s, 100), (vec![0, 0], vec![1]), "its counts follow");
    assert_eq!(
        s.apply_poll_update(&update(100, 1, [1, 0], ME, &[1])).len(),
        1
    );
    let again = s.apply_chat_message(&wire(100, 0, [0, 0], &[]), Rev(2));
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(poll(&s, 100), (vec![1, 0], vec![1]));
    // So does a revalidation that was read before the vote.
    let t = s.begin_fetch(w()).unwrap();
    let p = page(vec![wire(100, 0, [0, 0], &[])], true);
    s.finish_fetch(t, &[p], true, true, Rev(3));
    assert_eq!(poll(&s, 100), (vec![1, 0], vec![1]));
}
