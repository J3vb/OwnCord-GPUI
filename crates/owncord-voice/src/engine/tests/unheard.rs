//! Somebody whose sound arrives and does not decrypt.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;
use crate::room::Packets;

/// What a room counts while sound keeps coming in, one reading after another.
fn arriving(script: &Script, readings: u64) {
    let of = |n: u64| RoomCounters {
        inbound: HashMap::from([(
            "a".to_owned(),
            Packets {
                arrived: n * 100,
                ..Packets::default()
            },
        )]),
        ..RoomCounters::default()
    };
    let mut counters = script.counters.lock().unwrap();
    counters.extend((1..=readings).map(of));
}

fn with_sound() -> Harness {
    let script = Arc::new(Script::default());
    Harness::with_script(script.clone(), FakeAudio::new(script))
}

/// A call in which 7 speaks, as the media server hears it.
async fn speaking(h: &Harness, a: VoiceOwner) -> mpsc::Sender<Vec<i16>> {
    h.start(a, KeyRole::Holder);
    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: [ME, 7].map(participant).to_vec(),
        },
    ));
    h.settle().await;
    arriving(&h.script, 60);
    let (track, pcm) = remote_track("TR_v", 7);
    h.script.signal(1, track).await;
    h.script.signal(1, RoomSignal::Speakers(vec![uid(7)])).await;
    pcm
}

async fn seconds(h: &Harness, n: u32) {
    for _ in 0..n {
        tokio::time::sleep(Duration::from_secs(1)).await;
        h.settle().await;
    }
}

fn about(outputs: Vec<String>) -> Vec<String> {
    let about = |o: &String| o == "announce" || o.starts_with("NotDecrypted");
    outputs.into_iter().filter(about).collect()
}

/// The key is asked for again, then the client is told, until a sound comes.
#[tokio::test(start_paused = true)]
async fn somebody_whose_sound_does_not_decrypt_is_asked_about_and_told() {
    let mut h = with_sound();
    let a = owner(1);
    let pcm = speaking(&h, a).await;
    assert_eq!(about(h.outputs(a).await), ["announce"], "the join's own");
    // What is decoded without the right key.
    pcm.send(vec![0; FRAME]).await.unwrap();
    seconds(&h, 5).await;
    assert_eq!(about(h.outputs(a).await), ["announce"]);
    seconds(&h, 4).await;
    let told = about(h.outputs(a).await);
    assert_eq!(told, ["NotDecrypted([UserId(7)])"]);

    pcm.send(vec![2_000; FRAME]).await.unwrap();
    seconds(&h, 1).await;
    assert_eq!(about(h.outputs(a).await), ["NotDecrypted([])"]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn somebody_who_is_heard_or_shares_a_sound_that_is_not_played_is_not() {
    for shares in [false, true] {
        let mut h = with_sound();
        let a = owner(1);
        let pcm = speaking(&h, a).await;
        h.outputs(a).await;
        if shares {
            let music = owncord_voice_api::SoundSource {
                user: uid(7),
                sound: SharedSound::Music,
            };
            let shared = RoomSignal::SharedSounds(vec![music]);
            h.script.signal(1, shared).await;
        }
        for _ in 0..12 {
            if !shares {
                pcm.send(vec![2_000; FRAME]).await.unwrap();
            }
            seconds(&h, 1).await;
        }
        assert_eq!(about(h.outputs(a).await), [""; 0], "{shares}");
        h.engine.close().await;
    }
}
