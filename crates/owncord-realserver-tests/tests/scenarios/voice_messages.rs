//! A voice message against the real server: recorded, sent beside the draft,
//! and played by somebody else.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use owncord_client::clips::{decode_clip, voice_clip};
use owncord_client::recorder::{MicInput, MicState, MicStream, Recorder, Sound};

use crate::actions::{World, seen};
use crate::harness::until;

/// A microphone that hears what the test says.
#[derive(Default)]
struct Mic(Mutex<Option<Sound>>);

struct Open;

impl MicStream for Open {
    fn state(&self) -> MicState {
        MicState::Open
    }
}

impl MicInput for Mic {
    fn open(&self, sound: Sound) -> Box<dyn MicStream> {
        *self.0.lock().unwrap() = Some(sound);
        Box::new(Open)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn voice_messages() {
    let world = World::start().await;
    let general = world.seeded.general;
    let (mut alice, _) = world.device("alice").await;
    let mut policy = None;
    seen(&mut alice, "the policies", |d| {
        policy = d.view.policies.as_ref().map(|p| p.upload.clone());
        policy.is_some()
    })
    .await;

    let mic = Mic::default();
    let recorder = Recorder::start(&mic);
    for piece in 0..200_i16 {
        let at = |i: usize| {
            if i % 100 < 50 {
                piece * 50
            } else {
                -piece * 50
            }
        };
        let frame: Vec<i16> = (0..480).map(at).collect();
        (mic.0.lock().unwrap().as_mut().unwrap())(&frame);
    }
    let done = recorder.stop().unwrap().unwrap();
    let (h, sid) = (alice.h(), alice.sid());
    h.uploads()
        .send_file(sid, general, done.file, &policy.unwrap(), None)
        .unwrap()
        .await
        .unwrap()
        .unwrap();

    // Bob opens the channel once it is there.
    seen(&mut alice, "her voice message", |d| {
        d.view
            .windows
            .values()
            .flatten()
            .any(|r| !r.attachments.is_empty() && r.server_id().is_some())
    })
    .await;
    let (mut bob, _) = world.device("bob").await;
    let mut got = None;
    until("the voice message at bob's", || {
        let rows = bob.rows(general);
        got = rows.iter().find_map(|r| r.attachments.first().cloned());
        got.is_some()
    })
    .await;
    let got = got.unwrap();
    let clip = voice_clip(&got).expect("shown as a voice message");
    assert_eq!((clip.length, clip.bars), (done.length, done.bars));
    let fetch = bob.h().clip_fetch();
    let file = fetch.fetch_clip(bob.sid(), got.id, 1 << 20).await.unwrap();
    let sound = decode_clip(file.bytes, Some("ogg"), &AtomicBool::new(false)).unwrap();
    assert!(sound.duration() >= done.length);

    for device in [alice, bob] {
        device.assert_protocol_clean();
        device.shutdown().await;
    }
}
