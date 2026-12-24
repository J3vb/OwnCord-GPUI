use super::*;
use owncord_proto::RoleId;
use owncord_proto::payloads::Presence;
use serde_json::json;

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn wire_member(id: i64, name: &str, status: &str) -> WireMember {
    serde_json::from_value(json!({
        "id": id, "username": name, "avatar": null, "role": "member",
        "role_ids": [4], "status": status, "display_name": null,
        "about": "bio", "custom_status": "busy"
    }))
    .unwrap()
}

fn role(id: i64, name: &str, pos: i64) -> WireRole {
    serde_json::from_value(json!({
        "id": id, "name": name, "permissions": 1, "position": pos
    }))
    .unwrap()
}

fn ready<'a>(members: &'a [WireMember], roles: &'a [WireRole]) -> ReadyMembers<'a> {
    ReadyMembers {
        members,
        roles,
        timeouts: Some(&[]),
        activities: None,
        listening: None,
    }
}

#[test]
fn ready_snapshots_once_and_keeps_arcs_when_nothing_changed() {
    let mut m = Members::new();
    let members = [
        wire_member(1, "a", "online"),
        wire_member(2, "b", "offline"),
    ];
    let roles = [role(4, "Member", 1)];
    let d = m.apply_ready(ready(&members, &roles));
    assert!(matches!(d[0], DeltaKind::MembersSnapshot { .. }));
    assert!(matches!(d[1], DeltaKind::RolesChanged { .. }));
    assert_eq!(d.len(), 2);
    // An offline member shows no custom status (what ready shows).
    assert_eq!(m.presence(uid(2)).unwrap().custom_status, None);
    assert_eq!(
        m.presence(uid(1)).unwrap().custom_status.as_deref(),
        Some("busy")
    );
    let a = Arc::clone(m.get(uid(1)).unwrap());
    assert!(m.apply_ready(ready(&members, &roles)).is_empty());
    assert!(Arc::ptr_eq(&a, m.get(uid(1)).unwrap()));
    // An absent hoist reads as hoisted; an explicit false stays false.
    assert!(m.roles()[0].hoist);
    let mut flat = role(5, "Flat", 0);
    flat.hoist = Some(false);
    m.set_roles(&[flat]);
    assert!(!m.roles()[0].hoist);
}

#[test]
fn ready_joins_games_and_songs_and_drops_blank_ones() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online"), wire_member(2, "b", "online")];
    let games: Vec<ReadyActivity> = serde_json::from_value(json!([
        {"user_id": 1, "name": "Factorio", "started_at": 5},
        {"user_id": 2, "name": "  ", "started_at": 5}
    ]))
    .unwrap();
    let songs: Vec<ReadyListening> = serde_json::from_value(json!([
        {"user_id": 2, "title": "t", "artist": null, "player": "p", "started_at": 1, "duration_ms": 0}
    ]))
    .unwrap();
    m.apply_ready(ReadyMembers {
        activities: Some(&games),
        listening: Some(&songs),
        ..ready(&members, &[])
    });
    assert_eq!(
        m.presence(uid(1))
            .unwrap()
            .activity
            .as_ref()
            .unwrap()
            .name
            .as_ref(),
        "Factorio"
    );
    assert!(m.presence(uid(2)).unwrap().activity.is_none());
    assert_eq!(
        m.presence(uid(2))
            .unwrap()
            .listening
            .as_ref()
            .unwrap()
            .artist
            .as_ref(),
        ""
    );
}

#[test]
fn join_keeps_earlier_presence_text_and_absent_status_is_offline() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online")];
    m.apply_ready(ready(&members, &[]));
    let j: MemberJoin = serde_json::from_value(json!({
        "user": {"id": 1, "username": "a", "role": "member", "role_ids": [4], "about": "bio"}
    }))
    .unwrap();
    let online: MemberJoin = serde_json::from_value(json!({
        "user": {"id": 1, "username": "a", "role": "member", "role_ids": [4], "about": "bio"},
        "status": "idle"
    }))
    .unwrap();
    m.apply_join(&online);
    assert_eq!(
        m.presence(uid(1)).unwrap().custom_status.as_deref(),
        Some("busy"),
        "a present member keeps the text a presence told"
    );
    let d = m.apply_join(&j);
    let p = m.presence(uid(1)).unwrap();
    assert_eq!(p.status, UserStatus::Offline);
    assert_eq!(p.custom_status, None, "offline shows no text");
    assert!(matches!(d.as_slice(), [DeltaKind::PresenceChanged { .. }]));
    // A new member arrives with the frame's status.
    let j: MemberJoin = serde_json::from_value(json!({
        "user": {"id": 9, "username": "new", "role": "member", "role_ids": [4]},
        "status": "online"
    }))
    .unwrap();
    let d = m.apply_join(&j);
    assert!(matches!(
        d.as_slice(),
        [
            DeltaKind::MemberChanged { .. },
            DeltaKind::PresenceChanged { .. }
        ]
    ));
    assert_eq!(m.presence(uid(9)).unwrap().status, UserStatus::Online);
}

#[test]
fn role_updates_apply_in_order_and_skip_unknown_members() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online")];
    m.apply_ready(ready(&members, &[]));
    let ups: Vec<MemberUpdate> = serde_json::from_value(json!([
        {"user_id": 1, "role": "mod", "role_ids": [3, 4]},
        {"user_id": 7, "role": "mod", "role_ids": [3]},
        {"user_id": 1, "role": "admin", "role_ids": [2, 3, 4]}
    ]))
    .unwrap();
    let d = m.apply_role_updates(&ups);
    assert_eq!(d.len(), 2);
    let row = m.get(uid(1)).unwrap();
    assert_eq!(&*row.top_role, "admin");
    assert_eq!(row.role_ids.first(), Some(&RoleId::new(2).unwrap()));
    assert!(m.get(uid(7)).is_none());
    assert!(m.apply_role_updates(&ups[2..]).is_empty());
}

#[test]
fn user_update_replaces_null_and_keeps_absent_fields() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online")];
    m.apply_ready(ready(&members, &[]));
    let u: UserUpdate = serde_json::from_value(json!({
        "user_id": 1, "username": "renamed", "about": null, "display_name": "Nick"
    }))
    .unwrap();
    assert_eq!(m.apply_user_update(&u).len(), 1);
    let row = m.get(uid(1)).unwrap();
    assert_eq!(&*row.name, "Nick");
    assert_eq!(&*row.username, "renamed");
    assert_eq!(row.about, None);
    // Clearing the nickname falls back to the handle.
    let u: UserUpdate = serde_json::from_value(json!({
        "user_id": 1, "username": "renamed", "display_name": null
    }))
    .unwrap();
    m.apply_user_update(&u);
    assert_eq!(&*m.get(uid(1)).unwrap().name, "renamed");
    let unknown: UserUpdate =
        serde_json::from_value(json!({"user_id": 8, "username": "x"})).unwrap();
    assert!(m.apply_user_update(&unknown).is_empty());
}

#[test]
fn ban_removes_member_and_presence_ignores_unknown() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online")];
    m.apply_ready(ready(&members, &[]));
    assert_eq!(
        m.apply_ban(uid(1)),
        vec![DeltaKind::MemberRemoved { user: uid(1) }]
    );
    assert!(m.apply_ban(uid(1)).is_empty());
    assert!(m.presence(uid(1)).is_none());
    assert!(
        m.set_presence(uid(1), PresenceRow::new(UserStatus::Online))
            .is_empty()
    );
}

#[test]
fn timeouts_replace_wholesale_and_unreadable_times_are_dropped() {
    let mut m = Members::new();
    let list: Vec<WireTimeout> = serde_json::from_value(json!([
        {"user_id": 2, "expires_at": "2026-10-15T13:00:00Z"},
        {"user_id": 1, "expires_at": "not a time"}
    ]))
    .unwrap();
    let d = m.set_timeouts(&list);
    assert_eq!(d.len(), 1);
    assert_eq!(m.timeouts().len(), 1);
    assert_eq!(m.timeouts()[0].user, uid(2));
    assert_eq!(m.timeouts()[0].expires_at_ms, 1_792_069_200_000);
    assert!(m.set_timeouts(&list).is_empty());
    // A device clock a minute behind the server's: the same moment here.
    m.set_clock_offset(60_000);
    m.set_timeouts(&list);
    assert_eq!(m.timeouts()[0].expires_at_ms, 1_792_069_140_000);
    m.set_clock_offset(0);
    m.set_timeouts(&list);
    // An older server's ready without the key clears them.
    let members = [wire_member(1, "a", "online")];
    let d = m.apply_ready(ReadyMembers {
        timeouts: None,
        ..ready(&members, &[])
    });
    assert!(
        matches!(d.last(), Some(DeltaKind::TimeoutsChanged { timeouts }) if timeouts.is_empty())
    );
}

#[test]
fn user_update_without_a_key_clears_the_pinned_one() {
    let mut m = Members::new();
    let mut w = wire_member(1, "a", "online");
    w.identity_public_key = Some("k1".into());
    m.apply_ready(ready(&[w], &[]));
    let u: UserUpdate = serde_json::from_value(json!({"user_id": 1, "username": "a"})).unwrap();
    m.apply_user_update(&u);
    assert_eq!(m.get(uid(1)).unwrap().identity_public_key, None);
}

fn presence(v: serde_json::Value) -> Presence {
    serde_json::from_value(v).unwrap()
}

#[test]
fn presence_replaces_what_it_carries_and_keeps_what_it_omits() {
    let mut m = Members::new();
    m.apply_ready(ready(&[wire_member(1, "a", "online")], &[]));
    let d = m.apply_presence(&presence(json!({
        "user_id": 1, "status": "dnd",
        "activity": {"name": "Factorio", "started_at": 3}, "mobile": true
    })));
    assert_eq!(d.len(), 1);
    let p = m.presence(uid(1)).unwrap();
    assert_eq!(p.status, UserStatus::Dnd);
    assert_eq!(p.custom_status.as_deref(), Some("busy"), "absent keeps");
    assert!(p.mobile);
    assert!(p.activity.is_some());
    // null clears; the same frame twice emits nothing.
    let clear = presence(json!({"user_id": 1, "status": "dnd", "custom_status": null,
        "activity": null, "listening": null}));
    m.apply_presence(&clear);
    assert!(m.apply_presence(&clear).is_empty());
    let p = m.presence(uid(1)).unwrap();
    assert_eq!(p.custom_status, None);
    assert!(p.activity.is_none());
    assert!(!p.mobile);
    // A user the list lacks is ignored.
    assert!(
        m.apply_presence(&presence(json!({"user_id": 9, "status": "online"})))
            .is_empty()
    );
}

/// Edge case: a full snapshot marks everyone it leaves out offline and
/// clears their text; an unknown entry is ignored.
#[test]
fn a_full_presence_batch_marks_the_rest_offline() {
    let mut m = Members::new();
    m.apply_ready(ready(
        &[wire_member(1, "a", "online"), wire_member(2, "b", "online")],
        &[],
    ));
    let updates = vec![
        presence(json!({"user_id": 1, "status": "idle", "custom_status": null})),
        presence(json!({"user_id": 9, "status": "online"})),
    ];
    let d = m.apply_presence_batch(&updates, true);
    assert_eq!(d.len(), 2);
    assert_eq!(m.presence(uid(1)).unwrap().status, UserStatus::Idle);
    let b = m.presence(uid(2)).unwrap();
    assert_eq!(b.status, UserStatus::Offline);
    assert_eq!(b.custom_status, None);
    // Not full: an unlisted member keeps their status.
    m.apply_presence_batch(
        &[presence(json!({"user_id": 2, "status": "online"}))],
        false,
    );
    m.apply_presence_batch(&[], false);
    assert_eq!(m.presence(uid(2)).unwrap().status, UserStatus::Online);
}

#[test]
fn offline_presence_without_text_keys_still_clears_the_text() {
    let mut m = Members::new();
    m.apply_ready(ready(&[wire_member(1, "a", "online")], &[]));
    m.apply_presence(&presence(json!({
        "user_id": 1, "status": "online", "activity": {"name": "Factorio", "started_at": 3}
    })));
    m.apply_presence(&presence(json!({"user_id": 1, "status": "offline"})));
    let p = m.presence(uid(1)).unwrap();
    assert_eq!(p.status, UserStatus::Offline);
    assert_eq!(p.custom_status, None);
    assert!(p.activity.is_none());
}

#[test]
fn status_lines_and_role_names_are_cleaned() {
    let mut a = wire_member(1, "a", "online");
    a.custom_status = Some("a\u{202e}b\nc".into());
    a.role = Some("mod\u{2067}erator".into());
    let mut b = wire_member(2, "b", "online");
    b.custom_status = Some("\u{3164}".into());
    let mut m = Members::new();
    m.apply_ready(ready(&[a, b], &[]));
    assert_eq!(
        m.presence(uid(1)).unwrap().custom_status.as_deref(),
        Some("ab c")
    );
    assert_eq!(&*m.get(uid(1)).unwrap().top_role, "moderator");
    assert_eq!(m.presence(uid(2)).unwrap().custom_status, None);
}

/// Another list than a server holds must not make every drawing slow.
#[test]
fn a_member_holds_each_role_once_and_a_server_so_many() {
    let mut m = Members::new();
    let members = [wire_member(1, "a", "online")];
    let roles: Vec<WireRole> = (1..2_000).map(|n| role(n, "r", n)).collect();
    m.apply_ready(ready(&members, &roles));
    assert_eq!(m.roles().len(), MAX_ROLES);

    let mut held = vec![7_i64; 10_000];
    held.push(8);
    let ups: Vec<MemberUpdate> = serde_json::from_value(json!([
        {"user_id": 1, "role": "mod", "role_ids": held}
    ]))
    .unwrap();
    m.apply_role_updates(&ups);
    let ids: Vec<i64> = (m.get(uid(1)).unwrap().role_ids.iter())
        .map(|r| r.get())
        .collect();
    assert_eq!(ids, [7, 8]);
}

#[test]
fn a_top_role_is_written_the_same_after_an_update() {
    let mut m = Members::new();
    m.apply_ready(ready(&[wire_member(1, "a", "online")], &[]));
    let update = MemberUpdate {
        user_id: uid(1),
        role: "Moderator".into(),
        role_ids: vec![],
    };
    m.apply_role_updates(&[update]);
    assert_eq!(&*m.get(uid(1)).unwrap().top_role, "moderator");
}
