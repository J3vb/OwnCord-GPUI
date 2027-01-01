//! What a call plays and tells of the others: tracks, speaking, statistics
//! and saved volumes.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;
use crate::room::Packets;

/// Headline edge case 2: a reconnect replaces the room while a remote
/// track is being played. The old room's reader is stopped and its ring
/// removed; the same track in the new room plays from a new ring.
#[tokio::test(start_paused = true)]
async fn a_lost_room_releases_its_tracks_and_the_new_room_plays_again() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.submit(VoiceDirective::SetPeerVolume {
        owner: a,
        user: uid(7),
        volume: owncord_voice_api::PeerVolume::new(50),
    });
    let (track, pcm) = remote_track("TR_a", 7);
    h.script.signal(1, track).await;
    h.settle().await;
    pcm.send(vec![10_000; 1_440]).await.unwrap();
    h.settle().await;
    let out = audio.play();
    let want = 10_000.0 / 32768.0 * 0.5;
    assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);
    assert!(h.script.log().contains(&Log::AddPeer {
        user: Some(7),
        key: 1
    }));

    // The room is lost mid-stream.
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "announce", "connected:true", "reconnecting"]
    );
    let log = h.script.log();
    assert!(log.contains(&Log::RemovePeer { key: 1 }));
    assert!(log.contains(&Log::Detach));
    assert!(pcm.is_closed(), "the old reader is stopped");

    tokio::time::advance(rejoin_delay(1)).await;
    h.settle().await;
    let (track, pcm) = remote_track("TR_a", 7);
    h.script.signal(2, track).await;
    h.settle().await;
    pcm.send(vec![10_000; 1_440]).await.unwrap();
    h.settle().await;
    assert!(h.script.log().contains(&Log::AddPeer {
        user: Some(7),
        key: 2
    }));
    assert!(h.script.log().contains(&Log::Frame { room: 2 }));
    // Still at the volume set for the call.
    let out = audio.play();
    assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);

    // The track ends: its ring goes, the reader stops.
    h.script
        .signal(
            2,
            RoomSignal::RemoteAudioEnded {
                sid: Arc::from("TR_a"),
            },
        )
        .await;
    h.settle().await;
    assert_eq!(h.script.log().last(), Some(&Log::RemovePeer { key: 2 }));
    assert!(pcm.is_closed());
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn an_unencrypted_remote_track_is_never_played_and_cryptor_states_are_passed_on() {
    use crate::audio::MediaEvent;
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let h = Harness::with_script(script, audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    // The room refused a track the publisher did not encrypt.
    h.script
        .signal(
            1,
            RoomSignal::RemoteAudioRefused {
                user: UserId::new(7),
            },
        )
        .await;
    h.settle().await;
    let log = h.script.log();
    assert!(log.contains(&Log::Media(MediaEvent::TrackRefused {
        user: UserId::new(7)
    })));
    assert!(!log.iter().any(|l| matches!(l, Log::AddPeer { .. })));
    // An encrypted track plays and is reported as such.
    let (track, _pcm) = remote_track("TR_ok", 7);
    h.script.signal(1, track).await;
    h.script
        .signal(
            1,
            RoomSignal::E2ee {
                user: UserId::new(7),
                ok: false,
                state: "decryption_failed",
            },
        )
        .await;
    h.settle().await;
    let log = h.script.log();
    assert!(log.contains(&Log::Media(MediaEvent::TrackPlayed {
        user: UserId::new(7),
        sound: Sound::Voice,
    })));
    assert!(log.contains(&Log::Media(MediaEvent::E2eeState {
        user: UserId::new(7),
        ok: false,
        state: "decryption_failed"
    })));
    h.engine.close().await;
}

/// Headline edge case 1: the room is lost while someone speaks. The ring
/// does not stay lit from before, and the same speaker is told again in
/// the new room.
#[tokio::test(start_paused = true)]
async fn others_speaking_is_told_while_in_the_room_and_again_after_a_rejoin() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: vec![participant(ME), participant(7), participant(8)],
        },
    ));
    h.settle().await;
    h.outputs(a).await;
    h.script
        .signal(1, RoomSignal::Speakers(vec![uid(7), uid(99)]))
        .await;
    assert_eq!(h.outputs(a).await, ["speaking:[7]"], "99 is not in it");
    // A member's own report replaces the detection.
    h.submit(signal(
        a,
        VoiceInboundEvent::Speaking {
            user: uid(8),
            speaking: Some(true),
        },
    ));
    assert_eq!(h.outputs(a).await, ["speaking:[7, 8]"]);
    // Muted: dark at once.
    h.submit(signal(
        a,
        VoiceInboundEvent::State(VoiceParticipant {
            server_muted: true,
            ..participant(8)
        }),
    ));
    assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
    // Silent: dark after the hold, by the timer alone.
    h.script.signal(1, RoomSignal::Speakers(vec![])).await;
    assert!(h.outputs(a).await.is_empty(), "held");
    tokio::time::advance(SPEAKER_HOLD).await;
    assert_eq!(h.outputs(a).await, ["speaking:[]"]);

    h.script.signal(1, RoomSignal::Speakers(vec![uid(7)])).await;
    assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(h.outputs(a).await, ["reconnecting"]);
    tokio::time::advance(rejoin_delay(1)).await;
    assert_eq!(h.outputs(a).await, ["connected:true"]);
    h.script.signal(2, RoomSignal::Speakers(vec![uid(7)])).await;
    assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_reconnected_room_tells_again_who_speaks_from_what_it_heard_since() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: vec![participant(ME), participant(7), participant(8)],
        },
    ));
    h.settle().await;
    h.outputs(a).await;
    h.script.signal(1, RoomSignal::Speakers(vec![uid(7)])).await;
    assert_eq!(h.outputs(a).await, ["speaking:[7]"]);
    h.script.signal(1, RoomSignal::Reconnecting).await;
    assert_eq!(h.outputs(a).await, ["reconnecting"]);
    h.submit(signal(
        a,
        VoiceInboundEvent::Speaking {
            user: uid(8),
            speaking: Some(true),
        },
    ));
    h.outputs(a).await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    assert_eq!(h.outputs(a).await, ["connected:true"], "nobody yet");
    h.script.signal(1, RoomSignal::Speakers(vec![uid(8)])).await;
    assert_eq!(h.outputs(a).await, ["speaking:[8]"], "7 is not lit again");
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn statistics_are_read_every_two_seconds_in_the_live_room_only() {
    let mut h = Harness::new();
    h.script.counters.lock().unwrap().extend([
        RoomCounters {
            rtt_ms: Some(23),
            audio_bytes_sent: 8_000,
            ..RoomCounters::default()
        },
        RoomCounters::default(),
    ]);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.outputs(a).await;
    tokio::time::advance(STATS_EVERY).await;
    h.settle().await;
    let (_, VoiceOutputKind::Stats(stats)) = h.next(a).await else {
        panic!("no statistics");
    };
    assert_eq!(stats.rtt_ms, Some(23));
    assert_eq!(stats.audio_send_bps, 32_000);
    // The room is gone: no more readings.
    h.script.signal(1, RoomSignal::Lost).await;
    h.script.hold();
    assert_eq!(h.outputs(a).await, ["reconnecting"]);
    tokio::time::advance(STATS_EVERY).await;
    h.outputs(a).await;
    assert_eq!(h.script.counters.lock().unwrap().len(), 1, "not read");
    h.engine.close().await;
}

/// The media server takes the time in which another microphone opens for one
/// late packet: that says nothing about the connection.
#[tokio::test(start_paused = true)]
async fn another_microphone_in_a_call_is_no_jitter() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio.clone());
    let sent = |(arrived, jitter_ms)| RoomCounters {
        outbound: HashMap::from([(
            "far".to_owned(),
            Packets {
                lost: 0,
                arrived,
                jitter_ms,
            },
        )]),
        ..RoomCounters::default()
    };
    let looks = [(100, 2), (200, 125), (300, 60), (400, 30)];
    h.script.counters.lock().unwrap().extend(looks.map(sent));
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.outputs(a).await;
    let mut shown = Vec::new();
    for look in 0..looks.len() {
        if look == 1 {
            audio.mic_opens.fetch_add(1, Ordering::SeqCst);
        }
        tokio::time::advance(STATS_EVERY).await;
        h.settle().await;
        let (_, VoiceOutputKind::Stats(stats)) = h.next(a).await else {
            panic!("no statistics");
        };
        shown.push(stats.jitter_ms);
    }
    assert_eq!(shown, [2, 0, 0, 30]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn saved_volumes_of_many_people_count_for_who_joins_later() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let h = Harness::with_script(script, audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.submit(VoiceDirective::SetPeerVolumes {
        owner: a,
        volumes: (2..2_000)
            .map(|u| (uid(u), PeerVolume::new(if u == 7 { 50 } else { 0 })))
            .collect(),
    });
    h.settle().await;
    let (track, pcm) = remote_track("TR_a", 7);
    h.script.signal(1, track).await;
    h.settle().await;
    pcm.send(vec![10_000; 1_440]).await.unwrap();
    h.settle().await;
    let want = 10_000.0 / 32768.0 * 0.5;
    assert!(audio.play().iter().all(|s| (*s - want).abs() < 1e-6));
    h.engine.close().await;
}
