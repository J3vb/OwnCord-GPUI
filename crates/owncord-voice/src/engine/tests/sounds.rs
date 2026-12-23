//! The music and share sound of others in a call.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{SharedSound, SoundSource};

use super::*;

const fn music(user: UserId) -> SoundSource {
    SoundSource {
        user,
        sound: SharedSound::Music,
    }
}

const fn stream(user: UserId) -> SoundSource {
    SoundSource {
        user,
        sound: SharedSound::Stream,
    }
}

fn hear(h: &Harness, owner: VoiceOwner, sounds: &[(SoundSource, u16)]) {
    let sounds = sounds.iter().map(|(s, v)| (*s, PeerVolume::new(*v)));
    h.submit(VoiceDirective::Hear {
        owner,
        sounds: sounds.collect(),
    });
}

/// What each room was asked to receive, in order.
fn asked(script: &Script) -> Vec<(u64, WantedSounds)> {
    let log = script.log().into_iter();
    log.filter_map(|l| match l {
        Log::Sounds { room, wanted } => Some((room, wanted)),
        _ => None,
    })
    .collect()
}

fn told(outputs: Vec<String>) -> Vec<String> {
    let about = |o: &String| o.starts_with("SharedSounds");
    outputs.into_iter().filter(about).collect()
}

#[tokio::test(start_paused = true)]
async fn only_the_sounds_the_user_plays_are_received_each_at_its_volume() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let h = Harness::with_script(script, audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    assert_eq!(asked(&h.script), []);

    // At volume 0 it is not received at all.
    hear(&h, a, &[(music(uid(7)), 50), (stream(uid(7)), 0)]);
    h.settle().await;
    let playing = WantedSounds::from([music(uid(7))]);
    assert_eq!(asked(&h.script), [(1, playing)]);

    // Another volume changes nothing at the media server.
    hear(&h, a, &[(music(uid(7)), 25)]);
    h.settle().await;
    assert_eq!(asked(&h.script).len(), 1);

    let (track, pcm) = remote_sound("TR_m", 7, Sound::Shared(SharedSound::Music));
    h.script.signal(1, track).await;
    let (voice, talk) = remote_track("TR_v", 7);
    h.script.signal(1, voice).await;
    for _ in 0..4 {
        pcm.send([8_000, 0].repeat(FRAME)).await.unwrap();
        talk.send(vec![1_000; FRAME]).await.unwrap();
    }
    h.settle().await;
    // Mono out: half of the left side at 25 %, and the voice at 100 %.
    let want = (8_000.0 * 0.25 / 2.0 + 1_000.0) / 32_768.0;
    let out = audio.play();
    assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);

    // An ended call is no longer asked for anything.
    hear(&h, owner(9), &[]);
    h.settle().await;
    assert_eq!(asked(&h.script).len(), 1);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_new_room_is_asked_for_the_same_sounds_and_the_list_starts_empty() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    hear(&h, a, &[(music(uid(7)), 100)]);
    h.settle().await;
    let shared = || RoomSignal::SharedSounds(vec![stream(uid(5)), music(uid(7))]);
    h.script.signal(1, shared()).await;
    // The same list again is no news.
    h.script.signal(1, shared()).await;
    let news = told(h.outputs(a).await);
    assert_eq!(news.len(), 1, "{news:?}");
    assert!(news[0].contains("Stream") && news[0].contains("Music"));

    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(told(h.outputs(a).await), ["SharedSounds([])"]);
    tokio::time::sleep(rejoin_delay(1) + Duration::from_millis(1)).await;
    h.settle().await;
    assert_eq!(h.script.joins(), [1, 2]);
    let playing = WantedSounds::from([music(uid(7))]);
    assert_eq!(asked(&h.script).last(), Some(&(2, playing)));
    h.engine.close().await;
}
