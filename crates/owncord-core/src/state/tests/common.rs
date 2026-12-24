//! The message and the open state several suites start from.

use super::*;

pub(super) fn msg(
    id: i64,
    ch: i64,
    user: i64,
    text: &str,
    cmid: Option<ClientMessageId>,
) -> ChatMessage {
    let mut v: ChatMessage = serde_json::from_value(serde_json::json!({
        "id": id, "channel_id": ch,
        "user": {"id": user, "username": format!("u{user}")},
        "content": text, "timestamp": "2026-12-16T00:00:00Z"
    }))
    .unwrap();
    v.client_message_id = cmid;
    v
}

pub(super) fn state() -> DomainState {
    let mut s = DomainState::new();
    s.set_me(Me {
        id: UserId::new(1).unwrap(),
        name: Arc::from("me"),
    });
    s.open_window(WindowKey(ChannelId::new(5).unwrap()), false);
    s
}
