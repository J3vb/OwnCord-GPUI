//! Reactions, pins and bulk deletes against pages and revalidations in flight.

use super::*;
use crate::delta::Rev;
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::MessageRow;
use crate::rows::{Reaction, ReplySnippet};
use crate::state::{Me, PageDir};
use owncord_proto::MessageId;
use owncord_proto::payloads::ChatEdited;
use owncord_proto::payloads::{CallLog, ChatMessage, Timestamp};
use owncord_proto::payloads::{
    ChatBulkDeleted, ChatDeleted, ChatPinned, MessagePage, ReactionAction, ReactionUpdate,
};
use owncord_proto::{ChannelId, UserId};
use std::sync::Arc;

const CH: i64 = 5;
const ME: i64 = 1;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn mid(id: i64) -> MessageId {
    MessageId::new(id).unwrap()
}

/// A message with `reactions` as `(emoji, count, me)`.
fn wire(id: i64, reactions: &[(&str, u32, bool)], pinned: bool) -> ChatMessage {
    let list: Vec<serde_json::Value> = reactions
        .iter()
        .map(|(e, c, me)| serde_json::json!({"emoji": e, "count": c, "me": me}))
        .collect();
    serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": CH,
        "user": {"id": 2, "username": "u2"},
        "content": format!("m{id}"), "timestamp": "2026-12-16T00:00:00Z",
        "reactions": list, "pinned": pinned
    }))
    .unwrap()
}

fn page(msgs: Vec<ChatMessage>, has_more: bool) -> MessagePage {
    MessagePage {
        messages: msgs.into(),
        has_more,
    }
}

/// A window holding ids 101..=200, with older history above.
fn opened() -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(ME).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let p = page(
        (101..=200).rev().map(|i| wire(i, &[], false)).collect(),
        true,
    );
    s.finish_fetch(t, &[p], true, true, Rev(1));
    s
}

fn row(s: &DomainState, id: i64) -> Arc<MessageRow> {
    s.window(w()).unwrap().rows.get(&mid(id)).cloned().unwrap()
}

fn update(id: i64, user: i64, emoji: &str, action: ReactionAction) -> ReactionUpdate {
    ReactionUpdate {
        message_id: mid(id),
        channel_id: ChannelId::new(CH).unwrap(),
        emoji: emoji.into(),
        user_id: UserId::new(user).unwrap(),
        action: Some(action),
    }
}

fn chips(r: &MessageRow) -> Vec<(String, u32, bool)> {
    r.reactions
        .iter()
        .map(|Reaction { emoji, count, me }| (emoji.to_string(), *count, *me))
        .collect()
}

#[test]
fn another_users_reaction_during_a_page_is_read_again_not_double_counted() {
    let mut s = opened();
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    // Message 50 is above the window: the live change finds no row, and
    // nobody knows whether the page read saw it.
    assert!(
        s.apply_reaction_update(&update(50, 3, "👍", ReactionAction::Add))
            .is_empty()
    );
    let older = page(
        (1..=100)
            .rev()
            .map(|i| wire(i, if i == 50 { &[("👍", 1, false)] } else { &[] }, false))
            .collect(),
        false,
    );
    s.finish_page(t, Ok(&older));
    let checks = s.take_rechecks();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].message, mid(50));
    assert!(s.take_rechecks().is_empty());
    // A second user reacts while the re-read runs: read once more.
    s.apply_reaction_update(&update(50, 4, "👍", ReactionAction::Add));
    let truth = page(vec![wire(50, &[("👍", 2, false)], false)], false);
    let (_, next) = s.finish_recheck(checks[0], Ok(&truth));
    let next = next.unwrap();
    let (d, again) = s.finish_recheck(next, Ok(&truth));
    assert!(again.is_none());
    assert!(d.is_empty(), "the live change already made it 2");
    assert_eq!(chips(&row(&s, 50)), vec![("👍".into(), 2, false)]);
}

/// Edge case: every read of a row fails, as while the connection is away.
#[test]
fn a_read_given_up_leaves_its_window_to_the_next_connection() {
    let mut s = opened();
    s.queue_recheck(w(), mid(150));
    let mut next = s.take_rechecks().pop();
    assert!(next.is_some());
    while let Some(ticket) = next {
        assert!(!s.is_behind(w()));
        next = s.finish_recheck(ticket, Err(())).1;
    }
    assert!(s.is_behind(w()));
    assert_eq!(s.begin_fetch(w()).unwrap().recheck_from, Some(mid(101)));
}

#[test]
fn own_reactions_and_pins_during_a_page_are_replayed_once() {
    let mut s = opened();
    let (t, _) = s.begin_page(w(), PageDir::Older).unwrap();
    s.apply_own_reaction(w(), mid(60), "🎉", ReactionAction::Add);
    s.apply_chat_pinned(&ChatPinned {
        message_id: mid(60),
        channel_id: ChannelId::new(CH).unwrap(),
        pinned: true,
    });
    // Read after the reaction (it is in the page) but before the pin.
    let older = page(
        (1..=100)
            .rev()
            .map(|i| wire(i, if i == 60 { &[("🎉", 1, true)] } else { &[] }, false))
            .collect(),
        false,
    );
    s.finish_page(t, Ok(&older));
    assert!(s.take_rechecks().is_empty());
    let r = row(&s, 60);
    assert_eq!(chips(&r), vec![("🎉".into(), 1, true)]);
    assert!(r.pinned);
    // The echo of the reaction changes nothing.
    assert!(
        s.apply_reaction_update(&update(60, ME, "🎉", ReactionAction::Add))
            .is_empty()
    );
}

#[test]
fn a_bulk_delete_removes_each_loaded_row() {
    let mut s = opened();
    let d = s.apply_chat_bulk_deleted(&ChatBulkDeleted {
        channel_id: ChannelId::new(CH).unwrap(),
        ids: vec![mid(200), mid(150), mid(7)],
    });
    assert_eq!(d.len(), 4, "also for the one not loaded");
    assert_eq!(
        d[3],
        DeltaKind::PinsChanged {
            channel: ChannelId::new(CH).unwrap()
        },
        "once, for the two not loaded"
    );
    assert!(!s.window(w()).unwrap().rows.contains_key(&mid(150)));
}

#[test]
fn reaction_counts_follow_add_and_remove_from_several_users() {
    let mut s = opened();
    s.apply_reaction_update(&update(150, 3, "👍", ReactionAction::Add));
    s.apply_own_reaction(w(), mid(150), "👍", ReactionAction::Add);
    s.apply_reaction_update(&update(150, 4, "❤️", ReactionAction::Add));
    assert_eq!(
        chips(&row(&s, 150)),
        vec![("👍".into(), 2, true), ("❤️".into(), 1, false)]
    );
    s.apply_reaction_update(&update(150, 3, "👍", ReactionAction::Remove));
    s.apply_own_reaction(w(), mid(150), "👍", ReactionAction::Remove);
    assert_eq!(chips(&row(&s, 150)), vec![("❤️".into(), 1, false)]);
    assert_eq!(s.own_reaction(w(), mid(150), "👍"), Some(false));
    assert_eq!(s.own_reaction(w(), mid(5), "👍"), None);
}

#[test]
fn deleting_a_parent_redacts_the_snippets_of_its_replies() {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(ME).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(w(), false);
    let t = s.begin_fetch(w()).unwrap();
    let reply: ChatMessage = serde_json::from_value(serde_json::json!({
        "id": 12, "channel_id": CH,
        "user": {"id": 2, "username": "u2"},
        "content": "yes", "timestamp": "2026-12-16T00:00:00Z",
        "reply_to": 11,
        "referenced_message": {
            "id": 11, "user": {"id": 3, "username": "u3"},
            "content": "secret plan", "deleted": false, "has_attachments": false
        }
    }))
    .unwrap();
    let p = page(vec![reply, wire(11, &[], false)], false);
    s.finish_fetch(t, &[p], true, true, Rev(1));
    assert!(matches!(
        row(&s, 12).reply.as_ref().unwrap().snippet,
        Some(ReplySnippet::Live { .. })
    ));

    // Editing the parent refreshes the snippet, cut to 100 characters.
    let long = "é".repeat(150);
    let d = s.apply_chat_edited(&ChatEdited {
        message_id: mid(11),
        channel_id: ChannelId::new(CH).unwrap(),
        content: long,
        edited_at: None,
        attachments: None,
        call: None,
        mentions: Vec::new(),
        mention_roles: Vec::new(),
        mentions_everyone: false,
        mentions_here: false,
    });
    assert_eq!(d.len(), 2, "the parent and its reply change");
    match &row(&s, 12).reply.as_ref().unwrap().snippet {
        Some(ReplySnippet::Live { text, .. }) => {
            assert_eq!(text.text().chars().count(), 100);
        }
        _ => panic!("expected a live snippet"),
    }

    let d = s.apply_chat_deleted(&ChatDeleted {
        message_id: mid(11),
        channel_id: ChannelId::new(CH).unwrap(),
    });
    assert!(
        d.iter()
            .any(|k| matches!(k, DeltaKind::MessageRemoved { .. }))
    );
    assert!(
        d.iter()
            .any(|k| matches!(k, DeltaKind::MessageReplaced { .. }))
    );
    let r = row(&s, 12);
    let reply = r.reply.as_ref().unwrap();
    assert_eq!(reply.id, mid(11));
    assert_eq!(reply.snippet, Some(ReplySnippet::Deleted));

    // A second delete of the same parent changes nothing.
    let again = s.apply_chat_deleted(&ChatDeleted {
        message_id: mid(11),
        channel_id: ChannelId::new(CH).unwrap(),
    });
    assert!(again.is_empty());
}

#[test]
fn an_own_pin_result_yields_to_a_pin_change_seen_since_it_started() {
    let mut s = opened();
    let pin = |pinned| ChatPinned {
        message_id: mid(150),
        channel_id: ChannelId::new(CH).unwrap(),
        pinned,
    };
    // Started, then someone else unpinned it before the result came.
    let since = s.change_number(w());
    s.apply_chat_pinned(&pin(false));
    assert!(s.apply_own_pin(&pin(true), since).is_empty());
    assert!(!row(&s, 150).pinned);
    // Nothing seen since: the result applies.
    let since = s.change_number(w());
    let d = s.apply_own_pin(&pin(true), since);
    assert!(matches!(d[0], DeltaKind::MessageReplaced { .. }));
    assert_eq!(
        d[1],
        DeltaKind::PinsChanged {
            channel: ChannelId::new(CH).unwrap()
        }
    );
    assert_eq!(d.len(), 2);
    assert!(row(&s, 150).pinned);
}

#[test]
fn a_pin_outside_the_loaded_rows_still_says_the_pins_changed() {
    let mut s = opened();
    let pinned = ChatPinned {
        message_id: mid(9_999),
        channel_id: ChannelId::new(CH).unwrap(),
        pinned: true,
    };
    assert_eq!(
        s.apply_chat_pinned(&pinned),
        [DeltaKind::PinsChanged {
            channel: ChannelId::new(CH).unwrap()
        }]
    );
    let elsewhere = ChatPinned {
        channel_id: ChannelId::new(CH + 1).unwrap(),
        ..pinned
    };
    assert_eq!(
        s.apply_chat_pinned(&elsewhere),
        [DeltaKind::PinsChanged {
            channel: ChannelId::new(CH + 1).unwrap()
        }],
        "no window for the channel"
    );
}

#[test]
fn a_call_ends_through_an_edit_and_a_plain_edit_keeps_it() {
    let mut s = opened();
    let edit = |call| ChatEdited {
        message_id: mid(150),
        channel_id: ChannelId::new(CH).unwrap(),
        content: "call".into(),
        edited_at: None,
        attachments: None,
        mentions: Vec::new(),
        call,
        mention_roles: Vec::new(),
        mentions_everyone: false,
        mentions_here: false,
    };
    let time = |t: &str| Timestamp(t.to_owned());
    let ended = CallLog {
        started_at: time("2026-12-22T10:00:00Z"),
        ended_at: Some(time("2026-12-22T10:05:00Z")),
        participants: Vec::new(),
    };
    assert!(row(&s, 150).call.is_none());
    s.apply_chat_edited(&edit(Some(ended.clone())));
    assert_eq!(row(&s, 150).call.as_deref(), Some(&ended));
    assert_eq!(row(&s, 150).edited_at, None, "no edited mark");
    s.apply_chat_edited(&edit(None));
    assert_eq!(row(&s, 150).call.as_deref(), Some(&ended));
}

#[test]
fn an_edit_or_delete_says_the_pins_changed_when_the_message_may_be_pinned() {
    let mut s = opened();
    let changed = DeltaKind::PinsChanged {
        channel: ChannelId::new(CH).unwrap(),
    };
    let edit = |id| ChatEdited {
        message_id: mid(id),
        channel_id: ChannelId::new(CH).unwrap(),
        content: "new".into(),
        edited_at: None,
        attachments: None,
        call: None,
        mentions: Vec::new(),
        mention_roles: Vec::new(),
        mentions_everyone: false,
        mentions_here: false,
    };
    let delete = |id| ChatDeleted {
        message_id: mid(id),
        channel_id: ChannelId::new(CH).unwrap(),
    };
    // A loaded row that is not pinned: the pins list cannot show it.
    assert!(!s.apply_chat_edited(&edit(150)).contains(&changed));
    assert!(!s.apply_chat_deleted(&delete(149)).contains(&changed));
    // A pinned one, and one not loaded.
    s.apply_chat_pinned(&ChatPinned {
        message_id: mid(150),
        channel_id: ChannelId::new(CH).unwrap(),
        pinned: true,
    });
    assert!(s.apply_chat_edited(&edit(150)).contains(&changed));
    assert!(s.apply_chat_edited(&edit(9_999)).contains(&changed));
    assert!(s.apply_chat_deleted(&delete(150)).contains(&changed));
    assert!(s.apply_chat_deleted(&delete(9_998)).contains(&changed));
    // Gone already: nothing to say again.
    assert!(s.apply_chat_deleted(&delete(150)).is_empty());
}

#[test]
fn a_recheck_from_before_a_resync_is_read_again() {
    let mut s = opened();
    s.queue_recheck(w(), mid(150));
    let mut t = s.take_rechecks();
    assert_eq!(t.len(), 1);
    let ticket = t.remove(0);
    let f = s.begin_fetch(w()).unwrap();
    let p = page(
        (101..=200).rev().map(|i| wire(i, &[], false)).collect(),
        true,
    );
    s.finish_fetch(f, &[p], true, true, Rev(2));
    let stale = page(vec![wire(150, &[("👍", 9, false)], false)], true);
    let (d, next) = s.finish_recheck(ticket, Ok(&stale));
    assert!(d.is_empty());
    let next = next.expect("read again");
    assert_eq!(next.attempt(), 2);
    assert!(row(&s, 150).reactions.is_empty());
}
