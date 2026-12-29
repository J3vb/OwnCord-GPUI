//! Live messages: duplicates, edits, the viewer's own echoes, slow mode and typing.

use super::common::{msg, state};
use super::*;
use owncord_proto::payloads::Timestamp;

#[test]
fn duplicate_chat_message_is_ignored_and_edits_replace() {
    let mut s = state();
    let m = msg(10, 5, 2, "a", None);
    assert_eq!(s.apply_chat_message(&m, Rev(1)).len(), 1);
    assert!(s.apply_chat_message(&m, Rev(2)).is_empty());
    let e: ChatEdited = serde_json::from_value(serde_json::json!({
        "message_id": 10, "channel_id": 5, "content": "b", "edited_at": "t"
    }))
    .unwrap();
    assert!(matches!(
        s.apply_chat_edited(&e).as_slice(),
        [DeltaKind::MessageReplaced { .. }]
    ));
}

#[test]
fn the_end_of_a_call_reaches_its_row_without_an_edited_mark() {
    let mut s = state();
    let row: ChatMessage = serde_json::from_value(serde_json::json!({
        "id": 10, "channel_id": 5, "user": {"id": 2, "username": "u2"},
        "content": "started a call.", "timestamp": "t", "kind": "call",
        "call": {"started_at": "a", "ended_at": null, "participants": [2]}
    }))
    .unwrap();
    s.apply_chat_message(&row, Rev(1));
    let end: ChatEdited = serde_json::from_value(serde_json::json!({
        "message_id": 10, "channel_id": 5, "content": "x", "edited_at": null,
        "kind": "call", "mentions": [],
        "call": {"started_at": "a", "ended_at": "b", "participants": [2, 1]}
    }))
    .unwrap();
    s.apply_chat_edited(&end);
    let win = s.window(WindowKey(ChannelId::new(5).unwrap())).unwrap();
    let row = win.rows().next().unwrap();
    let call = row.call.as_ref().unwrap();
    assert_eq!(call.ended_at.as_ref().map(|t| t.0.as_str()), Some("b"));
    assert_eq!(call.participants.len(), 2);
    assert_eq!(row.edited_at, None);
}

#[test]
fn an_edit_replaces_every_mention_the_message_had() {
    let mut s = state();
    s.apply_chat_message(&msg(10, 5, 2, "a", None), Rev(1));
    let edit = |body: serde_json::Value| -> ChatEdited {
        let mut e = serde_json::json!({"message_id": 10, "channel_id": 5, "content": "b"});
        for (k, v) in body.as_object().unwrap() {
            e[k] = v.clone();
        }
        serde_json::from_value(e).unwrap()
    };
    let mentions = |d: &[DeltaKind]| match d {
        [DeltaKind::MessageReplaced { row, .. }] => row.mentions.clone(),
        other => panic!("{other:?}"),
    };
    let d = s.apply_chat_edited(&edit(serde_json::json!({
        "mentions": [3], "mention_roles": [4],
        "mentions_everyone": true, "mentions_here": true
    })));
    let m = mentions(&d);
    assert!(m.everyone && m.here);
    assert_eq!((m.users.len(), m.roles.len()), (1, 1));
    // The next edit takes them all out again.
    let d = s.apply_chat_edited(&edit(serde_json::json!({
        "mentions": [], "mention_roles": [],
        "mentions_everyone": false, "mentions_here": false
    })));
    assert_eq!(mentions(&d), Mentions::default());
}

#[test]
fn send_ok_then_broadcast_reconciles_once() {
    let mut s = state();
    let ch = ChannelId::new(5).unwrap();
    let id = s
        .outbox_mut()
        .enqueue(ch, "hello", 1_800_000_000_000, [7; 16])
        .unwrap();
    let req = RequestId::from_random_bytes([1; 16]);
    s.outbox_mut()
        .frame_for(id, req, tokio::time::Instant::now());
    let ok = ChatSendOk {
        message_id: MessageId::new(20).unwrap(),
        timestamp: Timestamp("t".into()),
        client_message_id: Some(id),
        deduplicated: false,
        skipped_attachment_ids: Vec::new(),
    };
    assert!(matches!(
        s.apply_chat_send_ok(&ok, Some(req), Rev(1)).as_slice(),
        [DeltaKind::EchoReconciled { .. }]
    ));
    // The broadcast of the same message changes nothing visible but the
    // timestamp text; the deduplicated retry ack is a no-op.
    let m = msg(20, 5, 1, "hello", Some(id));
    let d = s.apply_chat_message(&m, Rev(2));
    assert!(
        d.iter()
            .all(|k| matches!(k, DeltaKind::MessageReplaced { .. }))
    );
    assert!(s.apply_chat_send_ok(&ok, Some(req), Rev(3)).is_empty());
    assert_eq!(s.window(WindowKey(ch)).unwrap().rows().count(), 1);
}

/// Slow mode counts from the first word that the server took the
/// message, once; a send it already had, and a viewer it does not hold
/// back, start nothing.
#[test]
fn slow_mode_starts_once_per_accepted_send() {
    let ch = ChannelId::new(5).unwrap();
    let now = Instant::now();
    let started = [DeltaKind::SlowModeStarted {
        channel: ch,
        at: now.into_std(),
    }];
    let with = |slow: i64, bypass: bool| {
        let mut s = state();
        let c: ReadyChannel = serde_json::from_value(serde_json::json!({
            "id": 5, "name": "c", "type": "text", "position": 0,
            "slow_mode": slow, "can_bypass_slow_mode": bypass
        }))
        .unwrap();
        s.channels.insert(ch, Arc::new(ChannelRow::from_wire(&c)));
        let id = s
            .outbox_mut()
            .enqueue(ch, "hello", 1_800_000_000_000, [7; 16])
            .unwrap();
        (s, msg(20, 5, 1, "hello", Some(id)))
    };
    let (mut s, m) = with(10, false);
    s.apply_chat_message(&m, Rev(1));
    assert_eq!(s.accepted_send(true, now).1, started);
    s.apply_chat_message(&m, Rev(2));
    assert!(s.accepted_send(true, now).1.is_empty());

    let (mut s, m) = with(10, false);
    s.apply_chat_message(&m, Rev(1));
    assert!(s.accepted_send(false, now).1.is_empty());
    assert!(s.accepted_send(true, now).1.is_empty(), "forgotten");

    for (slow, bypass) in [(10, true), (0, false)] {
        let (mut s, m) = with(slow, bypass);
        s.apply_chat_message(&m, Rev(1));
        assert!(s.accepted_send(true, now).1.is_empty());
    }
}

#[test]
fn a_reply_acked_before_its_broadcast_keeps_its_parent() {
    let mut s = state();
    let ch = ChannelId::new(5).unwrap();
    s.apply_chat_message(&msg(10, 5, 2, "the parent", None), Rev(1));
    let parent = MessageId::new(10).unwrap();
    let to = crate::outbox::ReplyTo {
        id: parent,
        ping: false,
    };
    let id = s
        .outbox_mut()
        .enqueue_reply(ch, "yes", Some(to), 1_800_000_000_000, [7; 16])
        .unwrap();
    let req = RequestId::from_random_bytes([1; 16]);
    s.outbox_mut()
        .frame_for(id, req, tokio::time::Instant::now());
    let ok = ChatSendOk {
        message_id: MessageId::new(20).unwrap(),
        timestamp: Timestamp("t".into()),
        client_message_id: Some(id),
        deduplicated: true,
        skipped_attachment_ids: Vec::new(),
    };
    let d = s.apply_chat_send_ok(&ok, Some(req), Rev(2));
    let [DeltaKind::EchoReconciled { row, .. }] = d.as_slice() else {
        panic!("{d:?}");
    };
    let reply = row.reply.as_ref().expect("reply kept");
    assert_eq!(reply.id, parent);
    assert!(matches!(
        &reply.snippet,
        Some(crate::rows::ReplySnippet::Live { text, .. }) if text.text() == "the parent"
    ));
}

fn echo_rows(s: &DomainState, w: WindowKey) -> Vec<MessageKey> {
    let DeltaKind::WindowSnapshot { rows, .. } = s.snapshot(w, Rev(99)) else {
        panic!("expected a snapshot");
    };
    rows.iter().map(|r| r.key).collect()
}

/// History brings the user's row in before its broadcast: the broadcast
/// still reconciles the echo, so the window shows one delivered row.
#[test]
fn a_broadcast_for_a_fetched_row_still_reconciles_the_echo() {
    let mut s = state();
    let w = WindowKey(ChannelId::new(5).unwrap());
    let id = s
        .outbox_mut()
        .enqueue(w.0, "hello", 1_800_000_000_000, [7; 16])
        .unwrap();
    let req = RequestId::from_random_bytes([1; 16]);
    s.outbox_mut()
        .frame_for(id, req, tokio::time::Instant::now());
    // History does not carry client_message_id.
    let ticket = s.begin_fetch(w).unwrap();
    let page = MessagePage {
        messages: vec![msg(20, 5, 1, "hello", None)].into(),
        has_more: false,
    };
    s.finish_fetch(ticket, &[page], true, true, Rev(2));
    let d = s.apply_chat_message(&msg(20, 5, 1, "hello", Some(id)), Rev(3));
    assert!(
        matches!(d.as_slice(), [DeltaKind::EchoReconciled { local, .. }] if *local == id),
        "{d:?}"
    );
    assert!(s.outbox().is_empty());
    let mid = MessageId::new(20).unwrap();
    assert_eq!(echo_rows(&s, w), vec![MessageKey::Server(mid)]);
}

#[test]
fn a_message_ends_its_author_typing_and_own_typing_is_ignored() {
    let mut s = state();
    let t0 = Instant::now();
    let c = ChannelId::new(5).unwrap();
    assert!(
        s.apply_typing(c, UserId::new(1).unwrap(), t0).is_empty(),
        "me"
    );
    assert_eq!(s.apply_typing(c, UserId::new(2).unwrap(), t0).len(), 1);
    let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
    assert!(matches!(
        d.as_slice(),
        [DeltaKind::TypingChanged { users, .. }, DeltaKind::MessagesAppended { .. }]
            if users.is_empty()
    ));
}

#[test]
fn a_replayed_message_leaves_typing_and_a_channel_delete_clears_it() {
    let mut s = state();
    let t0 = Instant::now();
    let c = ChannelId::new(5).unwrap();
    s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(1));
    s.apply_typing(c, UserId::new(2).unwrap(), t0);
    let d = s.apply_chat_message(&msg(10, 5, 2, "hi", None), Rev(2));
    assert!(
        !d.iter()
            .any(|k| matches!(k, DeltaKind::TypingChanged { .. })),
        "{d:?}"
    );
    // A channel this state never listed still tells the view its
    // typing set is gone.
    let other = ChannelId::new(77).unwrap();
    s.apply_typing(other, UserId::new(3).unwrap(), t0);
    assert!(matches!(
        s.apply_channel_delete(other).as_slice(),
        [DeltaKind::TypingChanged { users, .. }] if users.is_empty()
    ));
    assert!(s.apply_channel_delete(other).is_empty());
}

#[test]
fn a_self_rename_reaches_echoes_without_a_member_row() {
    let mut s = state();
    let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
        "user_id": 1, "username": "me2", "display_name": "Nick"
    }))
    .unwrap();
    assert!(s.apply_user_update(&u).is_empty(), "no member row");
    assert_eq!(&*s.me().unwrap().name, "Nick");
    let u: owncord_proto::payloads::UserUpdate = serde_json::from_value(serde_json::json!({
        "user_id": 1, "username": "me2", "display_name": null
    }))
    .unwrap();
    s.apply_user_update(&u);
    assert_eq!(&*s.me().unwrap().name, "me2");
}
