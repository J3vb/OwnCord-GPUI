//! The music and screen sound this client shares in a call.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{SoundAppId, SoundTarget};

use super::*;
use crate::app_sound::{AppSounds, SoundProblem, Tell, Told};

const MUSIC: SharedSound = SharedSound::Music;

struct Captured {
    target: SoundTarget,
    tell: Tell,
    alive: std::sync::Weak<()>,
}

/// Apps whose sound the test makes.
#[derive(Clone, Default)]
pub(super) struct FakeApps {
    captures: Arc<Mutex<Vec<Captured>>>,
}

impl AppSounds for FakeApps {
    fn apps(&self) -> Result<Vec<owncord_voice_api::SoundApp>, SoundProblem> {
        Ok(Vec::new())
    }

    fn start(
        &self,
        target: &SoundTarget,
        tell: Tell,
    ) -> Result<Box<dyn Send + Sync>, SoundProblem> {
        if *target == SoundTarget::Everything {
            return Err(SoundProblem::Unsupported);
        }
        let life = Arc::new(());
        self.captures.lock().unwrap().push(Captured {
            target: target.clone(),
            tell,
            alive: Arc::downgrade(&life),
        });
        Ok(Box::new(life))
    }
}

impl FakeApps {
    /// The capture started last tells this, as its thread would.
    pub(super) fn tell(&self, told: Told<'_>) {
        (self.captures.lock().unwrap().last_mut().unwrap().tell)(told);
    }

    fn play(&self, sample: i16) {
        self.tell(Told::Sound(&[sample; 960]));
    }

    /// Every capture so far: its target, and whether it still runs.
    pub(super) fn captures(&self) -> Vec<(SoundTarget, bool)> {
        let captures = self.captures.lock().unwrap();
        let one = |c: &Captured| (c.target.clone(), c.alive.strong_count() > 0);
        captures.iter().map(one).collect()
    }
}

fn app(process: u32) -> SoundTarget {
    SoundTarget::App(SoundAppId {
        process,
        program: Arc::from("player"),
    })
}

fn share(h: &Harness, owner: VoiceOwner, target: Option<SoundTarget>) {
    h.submit(VoiceDirective::ShareSound {
        owner,
        sound: MUSIC,
        target,
    });
}

/// What the rooms were asked about shared sounds.
fn asked(script: &Script) -> Vec<Log> {
    let about = |l: &Log| matches!(l, Log::PublishSound { .. } | Log::WithdrawSound { .. });
    script.log().into_iter().filter(about).collect()
}

const fn publish(room: u64) -> Log {
    Log::PublishSound { room, sound: MUSIC }
}

const fn withdraw(room: u64) -> Log {
    Log::WithdrawSound { room, sound: MUSIC }
}

async fn told(h: &mut Harness, owner: VoiceOwner) -> Vec<String> {
    let mut out = h.outputs(owner).await;
    out.retain(|o| o.contains("SoundShare"));
    out
}

/// A call in which the music of app 5 is heard.
async fn on_air() -> (Harness, VoiceOwner) {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(app(5)));
    assert_eq!(told(&mut h, a).await, ["SoundShare(Music, Starting)"]);
    // Nothing is published for an app that may not be there.
    assert_eq!(asked(&h.script), []);
    h.apps.tell(Told::Started);
    assert_eq!(told(&mut h, a).await, ["SoundShare(Music, On)"]);
    assert_eq!(asked(&h.script), [publish(1)]);
    (h, a)
}

fn heard(h: &Harness) -> Vec<(u64, SharedSound, i16)> {
    std::mem::take(&mut *h.script.heard.lock().unwrap())
}

#[tokio::test(start_paused = true)]
async fn music_is_sent_until_it_is_stopped_and_another_app_keeps_the_track() {
    let (mut h, a) = on_air().await;
    h.apps.play(7);
    assert_eq!(heard(&h), [(1, MUSIC, 7)]);

    // Another app: the same track goes on.
    share(&h, a, Some(app(6)));
    h.settle().await;
    assert_eq!(h.apps.captures(), [(app(5), false), (app(6), true)]);
    h.apps.tell(Told::Started);
    h.settle().await;
    h.apps.play(8);
    assert_eq!(heard(&h), [(1, MUSIC, 8)]);
    assert_eq!(asked(&h.script), [publish(1)]);

    share(&h, a, None);
    assert_eq!(
        told(&mut h, a).await.last().unwrap(),
        "SoundShare(Music, Off)"
    );
    assert_eq!(h.apps.captures().last(), Some(&(app(6), false)));
    // What the ending capture still tells goes nowhere.
    h.apps.play(9);
    assert_eq!(heard(&h), []);
    assert_eq!(asked(&h.script), [publish(1), withdraw(1)]);
    h.engine.close().await;
}

/// Edge case 1: the app closes while its music is shared.
#[tokio::test(start_paused = true)]
async fn an_app_that_closes_ends_the_share_and_says_so_once() {
    let (mut h, a) = on_air().await;
    h.apps.tell(Told::Ended(SoundProblem::Gone));
    assert_eq!(
        told(&mut h, a).await,
        ["error:SoundShare(Music, AppGone)", "SoundShare(Music, Off)"]
    );
    assert_eq!(asked(&h.script), [publish(1), withdraw(1)]);
    // It is not started again until the user asks.
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(told(&mut h, a).await, Vec::<String>::new());
    assert_eq!(h.apps.captures().len(), 1);
    share(&h, a, Some(app(5)));
    h.settle().await;
    assert_eq!(h.apps.captures().len(), 2);
    h.engine.close().await;
}

/// Edge case 2: the room reconnects while music plays.
#[tokio::test(start_paused = true)]
async fn the_music_comes_back_after_a_reconnect_and_in_a_new_room() {
    let (mut h, a) = on_air().await;
    // The SDK restored the connection, but not this publication.
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    h.script.sounds_gone.store(true, Ordering::SeqCst);
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1), withdraw(1), publish(1)]);
    h.apps.play(3);
    assert_eq!(heard(&h), [(1, MUSIC, 3)]);

    told(&mut h, a).await;
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(told(&mut h, a).await, ["SoundShare(Music, Starting)"]);
    h.apps.play(4);
    assert_eq!(heard(&h), []);
    tokio::time::sleep(rejoin_delay(1) + Duration::from_millis(1)).await;
    assert_eq!(told(&mut h, a).await, ["SoundShare(Music, On)"]);
    h.apps.play(5);
    assert_eq!(heard(&h), [(2, MUSIC, 5)]);
    // One capture all along.
    assert_eq!(h.apps.captures(), [(app(5), true)]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_share_stopped_while_it_is_published_is_withdrawn() {
    let mut h = Harness::new();
    let a = owner(1);
    let (go, gate) = oneshot::channel();
    h.script.sound_publishes.lock().unwrap().push_back(gate);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(app(5)));
    h.settle().await;
    h.apps.tell(Told::Started);
    h.settle().await;
    share(&h, a, None);
    h.settle().await;
    go.send(true).unwrap();
    assert_eq!(
        told(&mut h, a).await.last().unwrap(),
        "SoundShare(Music, Off)"
    );
    assert_eq!(asked(&h.script), [publish(1), withdraw(1)]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_share_that_cannot_be_sent_stops_and_says_why() {
    // The media server does not take it.
    let mut h = Harness::new();
    let a = owner(1);
    for _ in 0..MAX_PUBLISH_TRIES {
        let (no, gate) = oneshot::channel();
        no.send(false).unwrap();
        h.script.sound_publishes.lock().unwrap().push_back(gate);
    }
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(app(5)));
    h.settle().await;
    h.apps.tell(Told::Started);
    tokio::time::sleep(Duration::from_secs(60)).await;
    let out = told(&mut h, a).await;
    assert_eq!(
        out[1..],
        ["error:SoundShare(Music, NotSent)", "SoundShare(Music, Off)"]
    );
    assert_eq!(asked(&h.script).len(), MAX_PUBLISH_TRIES as usize);

    // The system has no such capture.
    share(&h, a, Some(SoundTarget::Everything));
    assert_eq!(
        told(&mut h, a).await,
        ["error:SoundShare(Music, Unsupported)"]
    );

    // The right to share is taken away.
    share(&h, a, Some(app(5)));
    h.settle().await;
    let refused = Rights {
        shared_sound: false,
        ..Rights::ALL
    };
    h.script.signal(1, RoomSignal::Rights(refused)).await;
    let out = told(&mut h, a).await;
    assert_eq!(
        out[1..],
        [
            "error:SoundShare(Music, NotAllowed)",
            "SoundShare(Music, Off)"
        ]
    );
    h.engine.close().await;
}
