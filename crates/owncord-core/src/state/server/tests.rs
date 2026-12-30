use std::sync::Arc;

use owncord_proto::payloads::{
    AuthOk, NotificationLevel, ServerSettings, SidebarPins, UploadPolicyUpdate, WireCategory,
    WireEmoji, WireSticker,
};
use owncord_proto::{CategoryId, ChannelId};
use serde_json::json;

use super::{DEFAULT_MAX_UPLOAD_BYTES, MAX_PINS, ServerState, emoji_by_shortcode};
use crate::delta::DeltaKind;

fn ch(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

fn pins(ids: &[i64], rev: u64) -> SidebarPins {
    SidebarPins {
        channel_ids: ids.iter().map(|i| ch(*i)).collect(),
        rev,
    }
}

fn held(s: &ServerState) -> Vec<i64> {
    s.sidebar_pins().iter().map(|c| c.get()).collect()
}

fn auth_ok(extra: serde_json::Value) -> AuthOk {
    let mut v = json!({
        "user": {"id": 1, "username": "me"},
        "server_name": "s",
        "replay_source": "none"
    });
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    serde_json::from_value(v).unwrap()
}

/// Edge case 1: two pin frames arrive out of order (a resend raced a
/// change). The older rev never undoes the newer list; an equal rev with a
/// different list (an access resend) is taken.
#[test]
fn an_older_pin_list_never_undoes_a_newer_one() {
    let mut s = ServerState::new();
    assert_eq!(
        s.apply_pins(&pins(&[12, 40], 7)),
        vec![DeltaKind::SidebarPinsChanged {
            channels: Arc::from([ch(12), ch(40)])
        }]
    );
    assert!(s.apply_pins(&pins(&[12], 6)).is_empty());
    assert_eq!(held(&s), [12, 40]);
    assert!(
        s.apply_pins(&pins(&[12, 40], 7)).is_empty(),
        "repeat is a no-op"
    );
    assert_eq!(
        s.apply_pins(&pins(&[40], 7)).len(),
        1,
        "equal rev, new verdict"
    );
    assert_eq!(held(&s), [40]);
    // A full reconnect's ready is authoritative whatever its rev; an absent
    // list keeps the one held.
    assert!(s.apply_ready_pins(None).is_empty());
    assert_eq!(held(&s), [40]);
    assert_eq!(s.apply_ready_pins(Some(&pins(&[5], 1))).len(), 1);
    assert_eq!(held(&s), [5]);
    assert_eq!(s.apply_pins(&pins(&[5, 6], 2)).len(), 1);
}

/// Edge case 2: a resume's `auth_ok` replaces every policy, so a value from
/// a frame the client got before the drop never outlives a reconnect, and
/// `server_settings` wins over the older field it duplicates.
#[test]
fn auth_ok_replaces_every_policy_and_settings_win() {
    let mut s = ServerState::new();
    assert_eq!(
        s.apply_auth_ok(&auth_ok(json!({}))).len(),
        1,
        "first one publishes"
    );
    s.apply_auth_ok(&auth_ok(json!({
        "upload_policy": {"max_upload_bytes": 10, "blocked_extensions": ["exe"]},
        "video_bitrate_cap": {"max_video_bitrate": 6_000_000},
        "notification_default": {"level": "all"},
        "server_settings": {"default_notification_level": "mentions", "voice_max_video_kbps": 2000}
    })));
    let p = s.policies();
    assert_eq!(p.upload.max_upload_bytes, 10);
    assert_eq!(p.notification_default, NotificationLevel::Mentions);
    assert_eq!(p.max_video_bitrate, 2_000_000);
    s.apply_upload_policy(&UploadPolicyUpdate {
        blocked_extensions: vec!["bat".into()],
        allowed_extensions: vec![],
    });
    s.apply_voice_text_chat(false);
    assert_eq!(
        s.policies().upload.max_upload_bytes,
        10,
        "size keeps auth_ok's"
    );
    assert_eq!(s.policies().upload.blocked_extensions, ["bat"]);
    // Reconnect to a server that sends no policies: the defaults return.
    let d = s.apply_auth_ok(&auth_ok(json!({})));
    assert_eq!(d.len(), 1);
    let p = s.policies();
    assert_eq!(p.upload.max_upload_bytes, DEFAULT_MAX_UPLOAD_BYTES);
    assert!(p.voice_text_chat);
    assert_eq!(p.game_activity, None);
    assert!(
        s.apply_auth_ok(&auth_ok(json!({}))).is_empty(),
        "unchanged: no delta"
    );
    s.apply_server_settings(&ServerSettings {
        game_activity_enabled: Some(false),
        voice_video_fec_enabled: Some(true),
        ..ServerSettings::default()
    });
    assert_eq!(s.policies().game_activity, Some(false));
    assert!(s.policies().video_fec);
}

/// One switch covers games and songs, but only on a server that knows songs,
/// also when that switch was off at `ready`.
#[test]
fn songs_show_where_the_server_knows_them_and_its_switch_is_on() {
    let mut s = ServerState::new();
    let ready = |s: &mut ServerState, caps: serde_json::Value| {
        s.apply_shares_supported(&serde_json::from_value(caps).unwrap());
    };
    s.apply_auth_ok(&auth_ok(json!({"game_activity_policy": {"enabled": true}})));
    ready(&mut s, json!({"game_activity": true}));
    assert!(s.policies().shows_games() && !s.policies().shows_songs());
    ready(
        &mut s,
        json!({"game_activity": true, "listening_activity": true}),
    );
    assert!(s.policies().shows_songs());
    s.apply_game_activity(false);
    assert!(!s.policies().shows_songs());
    ready(
        &mut s,
        json!({"game_activity": false, "listening_activity": false}),
    );
    s.apply_game_activity(true);
    assert!(s.policies().shows_songs());
    // `ready` alone, from a server that states no policy; a resume keeps it.
    ready(
        &mut s,
        json!({"game_activity": true, "listening_activity": true}),
    );
    s.apply_auth_ok(&auth_ok(json!({})));
    assert!(s.policies().shows_songs());
}

#[test]
fn link_cards_come_from_ready_and_survive_the_next_auth_ok() {
    let mut s = ServerState::new();
    s.apply_auth_ok(&auth_ok(json!({})));
    assert!(!s.policies().link_cards);
    assert_eq!(s.apply_link_cards(true).len(), 1);
    assert!(s.apply_link_cards(true).is_empty(), "unchanged: no delta");
    // A reconnect's auth_ok keeps the answer until its ready says again.
    assert!(s.apply_auth_ok(&auth_ok(json!({}))).is_empty());
    assert!(s.policies().link_cards);
    assert_eq!(s.apply_link_cards(false).len(), 1);
    assert!(!s.policies().link_cards);
}

#[test]
fn forums_come_from_ready_and_survive_the_next_auth_ok() {
    let mut s = ServerState::new();
    assert!(!s.policies().forums);
    assert_eq!(s.apply_forums(true).len(), 1);
    assert!(s.apply_forums(true).is_empty(), "unchanged: no delta");
    s.apply_auth_ok(&auth_ok(json!({})));
    assert!(s.policies().forums);
}

#[test]
fn threads_come_from_ready_and_survive_the_next_auth_ok() {
    let mut s = ServerState::new();
    s.apply_auth_ok(&auth_ok(json!({})));
    assert!(!s.policies().threads);
    assert_eq!(s.apply_threads(true).len(), 1);
    assert!(s.apply_threads(true).is_empty(), "unchanged: no delta");
    assert!(s.apply_auth_ok(&auth_ok(json!({}))).is_empty());
    assert!(s.policies().threads);
}

#[test]
fn pin_support_comes_from_ready_and_survives_the_next_auth_ok() {
    let mut s = ServerState::new();
    assert!(!s.policies().sidebar_pins, "off until a ready says so");
    assert_eq!(s.apply_pins_supported(true).len(), 1);
    assert!(s.apply_pins_supported(true).is_empty(), "no delta");
    assert!(s.apply_auth_ok(&auth_ok(json!({}))).is_empty());
    assert!(s.policies().sidebar_pins);
    assert_eq!(s.apply_pins_supported(false).len(), 1);
}

#[test]
fn categories_sort_and_keep_unchanged_rows() {
    let mut s = ServerState::new();
    let cat = |id: i64, name: &str, position: i64| WireCategory {
        id: CategoryId::new(id).unwrap(),
        name: name.into(),
        position,
    };
    s.apply_categories(&[cat(5, "Voice", 1), cat(2, "Hangout", 0)]);
    let first = s.categories();
    assert_eq!(&*first[0].name, "Hangout");
    assert!(
        s.apply_categories(&[cat(2, "Hangout", 0), cat(5, "Voice", 1)])
            .is_empty()
    );
    s.apply_categories(&[cat(2, "Hangout", 0), cat(5, "Calls", 1)]);
    assert!(Arc::ptr_eq(&first[0], &s.categories()[0]));
    assert_eq!(s.apply_categories(&[]).len(), 1);
    assert!(s.categories().is_empty());
}

#[test]
fn emoji_and_stickers_replace_wholesale_and_look_up_by_shortcode() {
    let mut s = ServerState::new();
    let e = |id: i64, code: &str| WireEmoji {
        id,
        shortcode: code.into(),
        url: format!("/api/v1/emoji/{id}/image"),
    };
    s.apply_emoji(&[e(7, "party_blob"), e(3, "wave")]);
    s.apply_emoji(&[e(3, "wave"), e(7, "party_blob"), e(9, "blob")]);
    let set = s.emoji();
    assert_eq!(
        set.iter().map(|r| &*r.shortcode).collect::<Vec<_>>(),
        ["blob", "party_blob", "wave"]
    );
    assert_eq!(emoji_by_shortcode(&set, "wave").map(|r| r.id), Some(3));
    assert!(emoji_by_shortcode(&set, "nope").is_none());
    assert_eq!(s.apply_emoji(&[]).len(), 1);
    assert!(s.emoji().is_empty());

    let st = |id: i64, name: &str| WireSticker {
        id,
        name: name.into(),
        emoji: Some(String::new()),
        url: format!("/api/v1/stickers/{id}/image"),
    };
    s.apply_stickers(&[st(1, "wave"), st(2, "Party")]);
    let set = s.stickers();
    assert_eq!(&*set[0].name, "Party");
    assert_eq!(set[0].emoji, None, "an empty related emoji is none");
}

/// Edge case 1 of F5b: a list read that started before a live
/// `emoji_update` must not undo it, and a read from an earlier `ready`
/// (a reconnect superseded it) never lands after a newer one.
#[test]
fn a_list_read_older_than_a_frame_or_a_newer_read_does_not_land() {
    let mut s = ServerState::new();
    let e = |id: i64, code: &str| WireEmoji {
        id,
        shortcode: code.into(),
        url: format!("/api/v1/emoji/{id}/image"),
    };
    let st = |id: i64| WireSticker {
        id,
        name: format!("s{id}"),
        emoji: None,
        url: format!("/api/v1/stickers/{id}/image"),
    };
    // A frame arrives while the read is out: the read's older list is dropped.
    let read = s.begin_list_read();
    s.apply_emoji(&[e(1, "new")]);
    assert!(s.apply_emoji_list(read, &[e(2, "old")]).is_empty());
    assert_eq!(&*s.emoji()[0].shortcode, "new");
    // The stickers of that read had no frame meanwhile: they land.
    assert_eq!(s.apply_sticker_list(read, &[st(1)]).len(), 1);

    // A reconnect starts a second read; the first one answers last.
    let first = s.begin_list_read();
    let second = s.begin_list_read();
    assert_eq!(s.apply_emoji_list(second, &[e(3, "fresh")]).len(), 1);
    assert!(s.apply_emoji_list(first, &[e(4, "stale")]).is_empty());
    assert!(s.apply_sticker_list(first, &[]).is_empty());
    assert_eq!(&*s.emoji()[0].shortcode, "fresh");
}

/// The server holds 50 pins, each once. Another list than that must not make
/// the sidebar slow.
#[test]
fn a_list_of_pins_holds_each_once_and_no_more_than_fit() {
    let mut s = ServerState::default();
    let shown = |d: Vec<DeltaKind>| match d.as_slice() {
        [DeltaKind::SidebarPinsChanged { channels }] => channels.len(),
        _ => 0,
    };
    let mut ids = vec![7; 1_000];
    ids.push(8);
    assert_eq!(shown(s.apply_pins(&pins(&ids, 1))), 2);
    assert_eq!(shown(s.apply_pins(&pins(&ids, 2))), 0, "the same list");
    let many: Vec<i64> = (1..10_000).collect();
    assert_eq!(shown(s.apply_pins(&pins(&many, 3))), MAX_PINS);
}
