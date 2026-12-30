//! The viewer's own status and running game.

use std::time::Duration;

use owncord_core::presence::PresenceChange;
use owncord_core::{SessionCommand, WallClock as _};
use owncord_proto::payloads::UserStatus;
use serde_json::json;

use crate::SessionHarness;
use crate::common::{Harness, ME, server};

fn presence(status: UserStatus, custom: Option<&str>) -> SessionCommand {
    SessionCommand::SetPresence(PresenceChange {
        status: Some(status),
        custom_status: custom.map(str::to_owned),
        ..PresenceChange::default()
    })
}

/// UI-14: changes inside the server's 10 s budget wait and go out as the
/// last one; a refused frame goes again in the next window, and a change
/// made offline goes out once connected.
#[tokio::test(start_paused = true)]
async fn presence_changes_wait_for_the_budget_and_survive_a_refusal() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("presence_update");
    h.handle
        .command(presence(UserStatus::Dnd, Some("focus")))
        .unwrap();
    h.until("first", Duration::from_secs(5), |h| sent(h).len() == 1)
        .await;
    assert_eq!(sent(&h)[0]["payload"]["status"], "dnd");
    assert_eq!(sent(&h)[0]["payload"]["custom_status"], "focus");
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    h.handle
        .command(presence(UserStatus::Online, None))
        .unwrap();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(sent(&h).len(), 1, "waits for the window");
    h.until("second", Duration::from_secs(10), |h| sent(h).len() == 2)
        .await;
    let second = &sent(&h)[1]["payload"];
    assert_eq!(second["status"], "online");
    assert!(second.get("custom_status").is_none());

    // Another client of the same user spent the budget: the server
    // refuses ours, and it goes again a window later.
    tokio::time::sleep(Duration::from_secs(12)).await;
    h.server.spend_presence_budget(ME);
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    h.until("refused", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(sent(&h).len(), 3, "waits a window after the refusal");
    h.until("retried", Duration::from_secs(10), |h| sent(h).len() == 4)
        .await;
    assert_eq!(sent(&h)[3]["payload"]["status"], "idle");

    // Changed offline: sent after the next auth.
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.handle
        .command(presence(UserStatus::Invisible, Some("")))
        .unwrap();
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    h.until("after auth", Duration::from_secs(15), |h| {
        sent(h).len() == 5
    })
    .await;
    let last = &sent(&h)[4]["payload"];
    assert_eq!(last["status"], "invisible");
    assert_eq!(last["custom_status"], "");
    h.finish().await;
}

/// UI-166: the game goes out once the server shows games, again after its
/// switch and after a reconnect, and a refusal is asked again only when the
/// app next says what runs.
#[tokio::test(start_paused = true)]
async fn the_running_game_follows_the_servers_switch_and_the_connection() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| -> Vec<serde_json::Value> {
        let frames = h.server.client_frames("activity_update");
        frames.iter().map(|f| f["payload"].clone()).collect()
    };
    let policy = |h: &Harness, on: bool| {
        h.server
            .broadcast("game_activity_policy", json!({ "enabled": on }));
    };
    let playing = || {
        SessionCommand::Playing(Some(owncord_core::game::PlayedGame {
            name: "Hades".into(),
            game: "Hades".into(),
            started_at_ms: 7,
        }))
    };
    let pause = || tokio::time::sleep(Duration::from_millis(100));
    h.handle.command(playing()).unwrap();
    pause().await;
    assert!(sent(&h).is_empty(), "this server shows no games");
    policy(&h, true);
    pause().await;
    let hades = json!({"activity": {"name": "Hades", "started_at": 7}});
    assert_eq!(sent(&h), std::slice::from_ref(&hades));

    // Refused: quiet until the app speaks again.
    let id = h.server.client_frames("activity_update")[0]["id"].clone();
    let refusal = json!({"code": "RATE_LIMITED", "message": "slow down"});
    let frame = json!({"type": "error", "id": id, "payload": refusal});
    h.server.inject(&frame.to_string());
    pause().await;
    assert_eq!(sent(&h).len(), 1);
    h.handle.command(playing()).unwrap();
    pause().await;
    assert_eq!(sent(&h).len(), 2);
    h.handle.command(playing()).unwrap();
    policy(&h, false);
    policy(&h, true);
    pause().await;
    assert_eq!(sent(&h).len(), 3, "the switch cleared it on the server");

    h.handle.command(SessionCommand::Playing(None)).unwrap();
    pause().await;
    assert_eq!(sent(&h)[3], json!({ "activity": null }));
    h.finish().await;
}

/// The song goes the same way, beside the game: one refused for now is not
/// queued, and a connection that was cut gets it once.
#[tokio::test(start_paused = true)]
async fn the_song_follows_the_servers_switch_and_the_connection() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| -> Vec<serde_json::Value> {
        let frames = h.server.client_frames("listening_update");
        let song = |f: &serde_json::Value| f["payload"]["listening"]["title"].clone();
        frames.iter().map(song).collect()
    };
    let play = |h: &Harness, title: &str| {
        let song = owncord_core::song::PlayedSong {
            title: title.into(),
            artist: "Band".into(),
            player: "Spotify".into(),
            started_at_ms: 7,
            duration_ms: 200_000,
        };
        h.handle
            .command(SessionCommand::Listening(Some(song)))
            .unwrap();
    };
    let policy = |h: &Harness, on: bool| {
        h.server
            .broadcast("game_activity_policy", json!({ "enabled": on }));
    };
    let pause = || tokio::time::sleep(Duration::from_millis(100));
    play(&h, "One");
    pause().await;
    assert!(sent(&h).is_empty(), "this server shows no songs");
    policy(&h, true);
    pause().await;
    assert_eq!(sent(&h), ["One"]);
    let id = h.server.client_frames("listening_update")[0]["id"].clone();
    let refusal = json!({"code": "RATE_LIMITED", "message": "slow down"});
    let frame = json!({"type": "error", "id": id, "payload": refusal});
    h.server.inject(&frame.to_string());
    pause().await;
    assert_eq!(sent(&h), ["One"], "quiet until the app speaks again");
    play(&h, "Two");
    pause().await;
    assert_eq!(sent(&h), ["One", "Two"]);

    h.server.cut_all();
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    policy(&h, true);
    pause().await;
    assert_eq!(sent(&h), ["One", "Two", "Two"]);
    h.handle.command(SessionCommand::Listening(None)).unwrap();
    pause().await;
    assert_eq!(sent(&h).len(), 4);
    assert_eq!(sent(&h)[3], serde_json::Value::Null);
    h.finish().await;
}

/// A reconnect sends no status the server already has, and a status chosen
/// on another device meanwhile stays.
#[tokio::test(start_paused = true)]
async fn a_reconnect_keeps_the_status_another_device_chose() {
    let mut h = Harness::mem(server());
    h.connected().await;
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.handle
        .command(presence(UserStatus::Online, None))
        .unwrap();
    h.until("sent", Duration::from_secs(5), |h| sent(h) == 1)
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    h.conn().fail_next_dials(1);
    h.server.cut_all();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.server.choose_status(ME, "invisible");
    h.until("reconnect", Duration::from_secs(60), |h| {
        h.auths().len() >= 2
    })
    .await;
    h.connected().await;
    // A custom status goes out with the account's status, not with the one
    // last chosen here.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!(sent(&h), 1, "nothing was put back");
    h.handle
        .command(SessionCommand::SetPresence(PresenceChange {
            custom_status: Some("brb".to_owned()),
            ..PresenceChange::default()
        }))
        .unwrap();
    h.until("text", Duration::from_secs(5), |h| sent(h) == 2)
        .await;
    let last = &h.server.client_frames("presence_update")[1]["payload"];
    assert_eq!(last["status"], "invisible");
    h.finish().await;
}

/// UI-84: a status for an hour shows when it ends and goes back to Online by
/// itself. One another device chose meanwhile stays.
#[tokio::test(start_paused = true)]
async fn a_status_for_an_hour_ends_unless_another_device_chose_one() {
    const HOUR: i64 = 3_600_000;
    let fake = server();
    fake.script(|s| {
        s.ready_patches.push_back(json!({"members": [{
            "id": ME, "username": "me", "role": "member", "status": "online",
        }]}));
    });
    let mut h = Harness::mem(fake);
    h.connected().await;
    let me = owncord_proto::UserId::new(ME).unwrap();
    let sent = |h: &Harness| -> Vec<String> {
        (h.server.client_frames("presence_update").iter())
            .map(|f| f["payload"]["status"].as_str().unwrap().to_owned())
            .collect()
    };
    let for_an_hour = |h: &Harness| {
        let until = i64::try_from(h.clock.now_ms()).unwrap() + HOUR;
        h.handle
            .command(SessionCommand::SetPresence(PresenceChange {
                status: Some(UserStatus::Dnd),
                until_ms: Some(until),
                ..PresenceChange::default()
            }))
            .unwrap();
        until
    };
    let until = for_an_hour(&h);
    h.until("sent", Duration::from_secs(5), |h| sent(h) == ["dnd"])
        .await;
    h.until("the end shows", Duration::from_secs(5), |h| {
        h.pump();
        (h.view.presence.get(&me)).is_some_and(|p| p.until_ms == Some(until))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(3_500)).await;
    assert_eq!(sent(&h), ["dnd"], "the hour is not over");
    h.until("the end", Duration::from_secs(120), |h| {
        sent(h) == ["dnd", "online"]
    })
    .await;
    h.pump();
    assert_eq!(h.view.presence[&me].status, UserStatus::Online);
    assert_eq!(h.view.presence[&me].until_ms, None);

    tokio::time::sleep(Duration::from_secs(20)).await;
    for_an_hour(&h);
    h.until("sent again", Duration::from_secs(5), |h| sent(h).len() == 3)
        .await;
    tokio::time::sleep(Duration::from_secs(20)).await;
    h.server.inject(
        &json!({"type": "presence", "payload": {"user_id": ME, "status": "invisible"}}).to_string(),
    );
    h.until("the other device", Duration::from_secs(5), |h| {
        h.pump();
        h.view.presence[&me].status == UserStatus::Invisible
    })
    .await;
    tokio::time::sleep(Duration::from_secs(7_200)).await;
    assert_eq!(sent(&h).len(), 3, "nothing put Online over it");
    h.finish().await;
}

/// An Idle chosen here stays chosen when `ready` shows the viewer Online,
/// as it does while another device is active.
#[tokio::test(start_paused = true)]
async fn a_chosen_idle_survives_a_ready_that_hides_it() {
    let mut h = Harness::mem(server());
    h.connected().await;
    h.handle.command(presence(UserStatus::Idle, None)).unwrap();
    let sent = |h: &Harness| h.server.client_frames("presence_update").len();
    h.until("sent", Duration::from_secs(5), |h| sent(h) == 1)
        .await;
    let me = owncord_proto::UserId::new(ME).unwrap();
    for n in 2..4 {
        tokio::time::sleep(Duration::from_secs(20)).await;
        h.server.script(|s| {
            s.force_full = true;
            s.ready_patches.push_back(json!({"members": [{
                "id": ME, "username": "me", "role": "member", "status": "online",
            }]}));
        });
        h.server.cut_all();
        h.until("reconnect", Duration::from_secs(60), |h| {
            h.auths().len() == n
        })
        .await;
        h.connected().await;
        h.handle.command(SessionCommand::Away(false)).unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert_eq!(sent(&h), 1, "no Online goes out");
        h.pump();
        assert_eq!(h.view.presence[&me].status, UserStatus::Idle);
    }
    h.finish().await;
}

/// Closed while automatically idle: the next session is Online again once
/// the app says the user is there.
#[tokio::test(start_paused = true)]
async fn an_automatic_idle_of_an_earlier_run_ends() {
    let s = server();
    s.choose_status(ME, "idle");
    let mut h = Harness::mem(s);
    h.connected().await;
    h.handle.command(SessionCommand::Away(false)).unwrap();
    h.until("online", Duration::from_secs(5), |h| {
        h.server
            .client_frames("presence_update")
            .iter()
            .any(|f| f["payload"]["status"] == "online")
    })
    .await;
    h.finish().await;
}
