//! What the app reports by itself: the user went away, a game runs, a song
//! plays. And the connection test, which asks the server's own routes.

use std::sync::{Arc, Mutex};

use owncord_client::connection_test::{StageStatus, TestStage};
use owncord_core::game::PlayedGame;
use owncord_core::song::PlayedSong;
use owncord_proto::payloads::UserStatus;

use super::actions::{World, seen};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn away_a_game_a_song_and_the_connection_test() {
    let world = World::start().await;
    let (mut alice, alice_id) = world.device("alice").await;
    let (mut bob, _) = world.device("bob").await;
    let h = alice.h();

    let started_at_ms = jiff::Timestamp::now().as_millisecond() - 60_000;
    let game = PlayedGame {
        name: "Factorio".into(),
        game: "factorio".into(),
        started_at_ms,
    };
    let playing = |name: Option<&'static str>| {
        move |d: &crate::harness::Device| {
            let shown = d.view.presence.get(&alice_id);
            let shown = shown.and_then(|p| p.activity.as_ref());
            shown.map(|g| &*g.name) == name
        }
    };
    h.share_game(Some(&game));
    seen(&mut bob, "alice's game", playing(Some("Factorio"))).await;
    h.share_game(None);
    seen(&mut bob, "the game over", playing(None)).await;

    let song = PlayedSong {
        title: "One".into(),
        artist: "Band".into(),
        player: "VLC".into(),
        started_at_ms,
        duration_ms: 200_000,
    };
    let hears = |title: Option<&'static str>| {
        move |d: &crate::harness::Device| {
            let shown = d.view.presence.get(&alice_id);
            let shown = shown.and_then(|p| p.listening.as_ref());
            shown.map(|s| &*s.title) == title
        }
    };
    h.share_song(Some(&song));
    seen(&mut bob, "alice's song", hears(Some("One"))).await;
    h.share_song(None);
    seen(&mut bob, "the song over", hears(None)).await;

    h.set_away(true);
    seen(&mut bob, "alice away", |d| {
        let shown = d.view.presence.get(&alice_id);
        shown.is_some_and(|p| p.status == UserStatus::Idle)
    })
    .await;

    let found = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&found);
    let test = h.connection_test(alice.sid, None);
    test.run(move |r| heard.lock().unwrap().push((r.stage, r.status)))
        .await;
    let passed: Vec<TestStage> = (found.lock().unwrap().iter())
        .filter(|(_, status)| *status == StageStatus::Passed)
        .map(|(stage, _)| *stage)
        .collect();
    let of_the_server = [TestStage::Server, TestStage::SignIn, TestStage::Messages];
    assert_eq!(passed, of_the_server);

    alice.pump();
    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}
