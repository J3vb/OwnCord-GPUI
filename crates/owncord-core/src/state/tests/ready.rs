//! What `ready` and channel frames put in the tree.

use super::common::{msg, state};
use super::*;

#[test]
fn a_channel_created_while_connected_counts_and_is_read() {
    let mut s = state();
    let new: owncord_proto::payloads::ReadyChannel = serde_json::from_value(
        serde_json::json!({"id": 9, "name": "new", "type": "text", "position": 0}),
    )
    .unwrap();
    let c = ChannelId::new(9).unwrap();
    s.apply_channel_upsert(&new);
    assert_eq!(s.unread(c), Some(UnreadRow::default()));
    s.apply_chat_message(&msg(4, 9, 2, "x", None), Rev(1));
    assert_eq!(s.unread(c).map(|u| u.unread), Some(1));
    // An update later keeps the counters.
    s.apply_channel_upsert(&new);
    assert_eq!(s.unread(c).map(|u| u.unread), Some(1));
}

/// A server without channels says so, or its list would seem to be on
/// its way for ever.
#[test]
fn a_ready_without_channels_tells_the_empty_tree() {
    let out = state().apply_ready(&[], Capabilities::default(), &[], None);
    let told = out
        .iter()
        .any(|d| matches!(d, DeltaKind::ChannelTreeChanged { channels } if channels.is_empty()));
    assert!(told, "{out:?}");
}

#[test]
fn ready_orders_channels_members_roles_timeouts_and_clears_typing() {
    use owncord_proto::payloads::{WireMember, WireRole, WireTimeout};
    let mut s = state();
    let t0 = Instant::now();
    s.apply_typing(ChannelId::new(5).unwrap(), UserId::new(2).unwrap(), t0);
    let channels: Vec<ReadyChannel> = serde_json::from_value(serde_json::json!([
        {"id": 5, "name": "general", "type": "text", "position": 0}
    ]))
    .unwrap();
    let members: Vec<WireMember> = serde_json::from_value(serde_json::json!([
        {"id": 2, "username": "b", "status": "online"}
    ]))
    .unwrap();
    let roles: Vec<WireRole> =
        serde_json::from_value(serde_json::json!([{"id": 4, "name": "Member"}])).unwrap();
    let timeouts: Vec<WireTimeout> = serde_json::from_value(serde_json::json!([
        {"user_id": 2, "expires_at": "2026-12-17T00:00:00Z"}
    ]))
    .unwrap();
    let d = s.apply_ready_with_members(
        &channels,
        Capabilities::default(),
        &[],
        None,
        Some(ReadyMembers {
            members: &members,
            roles: &roles,
            timeouts: Some(&timeouts),
            activities: None,
            listening: None,
        }),
    );
    let kinds: Vec<&str> = d
        .iter()
        .map(|k| match k {
            DeltaKind::ChannelTreeChanged { .. } => "tree",
            DeltaKind::TypingChanged { .. } => "typing",
            DeltaKind::MembersSnapshot { .. } => "members",
            DeltaKind::RolesChanged { .. } => "roles",
            DeltaKind::TimeoutsChanged { .. } => "timeouts",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["tree", "typing", "members", "roles", "timeouts"]);
    assert_eq!(s.next_typing_expiry(), None);
}
