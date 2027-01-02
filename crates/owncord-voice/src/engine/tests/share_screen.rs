//! The screen this client shares in a call.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{
    ScreenShare, ScreenSource, ShareMode, ShareQuality, ShareableScreen, SoundAppId, SoundTarget,
    VideoFormat,
};

use super::*;
use crate::room::Maker;
use crate::screen::{
    Encoded, Event, Output, Picture, Pixels, Request, RunningScreen, ScreenProblem, Screens, Shape,
    Size, SourceId, Tell,
};

/// What the owner of a capture and the test both see of it.
struct Life {
    shape: Mutex<Shape>,
    cursor: Mutex<bool>,
    silent: Arc<Mutex<Duration>>,
    end_panics: Arc<AtomicBool>,
    video: Mutex<Video>,
}

/// What one that gives video was asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Video {
    pub(super) keyframes: u32,
    pub(super) rests: bool,
    pub(super) preview: bool,
}

struct Captured {
    request: Request,
    tell: Tell,
    life: std::sync::Weak<Life>,
}

/// Screens whose pictures the test makes.
#[derive(Clone, Default)]
pub(super) struct FakeScreens {
    captures: Arc<Mutex<Vec<Captured>>>,
    silent: Arc<Mutex<Duration>>,
    /// The next capture that ends panics.
    pub(super) end_panics: Arc<AtomicBool>,
    /// The graphics card makes video.
    pub(super) makes_video: Arc<AtomicBool>,
    /// It turns out at once that it makes none of what is shared.
    pub(super) no_encoder: Arc<AtomicBool>,
}

struct Running(Arc<Life>);

impl Drop for Running {
    fn drop(&mut self) {
        let fails = self.0.end_panics.swap(false, Ordering::SeqCst);
        assert!(!fails, "screen capture failure");
    }
}

impl RunningScreen for Running {
    fn set_shape(&self, shape: Shape) {
        *self.0.shape.lock().unwrap() = shape;
    }

    fn set_cursor(&self, cursor: bool) {
        *self.0.cursor.lock().unwrap() = cursor;
    }

    fn silent_for(&self) -> Duration {
        *self.0.silent.lock().unwrap()
    }

    fn keyframe(&self) {
        self.0.video.lock().unwrap().keyframes += 1;
    }

    fn rest(&self, rests: bool) {
        self.0.video.lock().unwrap().rests = rests;
    }

    fn preview(&self, wanted: bool) {
        self.0.video.lock().unwrap().preview = wanted;
    }
}

impl Screens for FakeScreens {
    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem> {
        Err(ScreenProblem::Unsupported)
    }

    fn makes_video(&self) -> bool {
        self.makes_video.load(Ordering::SeqCst)
    }

    fn start(
        &self,
        request: Request,
        mut tell: Tell,
    ) -> Result<Box<dyn RunningScreen>, ScreenProblem> {
        if (request.source == SourceId::Screen { monitor: 0 }) {
            return Err(ScreenProblem::Gone);
        }
        if request.output == Output::Video && self.no_encoder.load(Ordering::SeqCst) {
            tell(Event::Ended(ScreenProblem::NoEncoder));
        }
        let life = Arc::new(Life {
            shape: Mutex::new(request.shape),
            cursor: Mutex::new(request.cursor),
            silent: self.silent.clone(),
            end_panics: self.end_panics.clone(),
            video: Mutex::default(),
        });
        self.captures.lock().unwrap().push(Captured {
            request,
            tell,
            life: Arc::downgrade(&life),
        });
        Ok(Box::new(Running(life)))
    }
}

fn grey(width: u32, height: u32, tell: impl FnOnce(Event<'_>)) {
    let row = width as usize;
    let grey = vec![128; row * height as usize];
    tell(Event::Picture(Picture {
        pixels: Pixels::Nv12 {
            y: &grey,
            uv: &grey,
            stride: row,
        },
        size: Size { width, height },
        at: std::time::Instant::now(),
        repeat: false,
    }));
}

impl FakeScreens {
    /// The capture started last tells this, as its thread would.
    pub(super) fn tell(&self, event: Event<'_>) {
        (self.captures.lock().unwrap().last_mut().unwrap().tell)(event);
    }

    /// The capture with this number, from 0, gives a grey picture.
    pub(super) fn picture_of(&self, capture: usize, width: u32, height: u32) {
        let picture = |event: Event<'_>| (self.captures.lock().unwrap()[capture].tell)(event);
        grey(width, height, picture);
    }

    /// It gives a grey picture of this size.
    pub(super) fn picture(&self, width: u32, height: u32) {
        grey(width, height, |event| self.tell(event));
    }

    /// Every capture so far: its source, and the height it is asked in while
    /// it runs.
    pub(super) fn captures(&self) -> Vec<(SourceId, Option<u32>)> {
        let captures = self.captures.lock().unwrap();
        let one = |c: &Captured| {
            let life = c.life.upgrade();
            let height = life.map(|l| l.shape.lock().unwrap().max.height);
            (c.request.source, height)
        };
        captures.iter().map(one).collect()
    }

    /// Whether each capture that still runs shows the pointer.
    pub(super) fn pointers(&self) -> Vec<bool> {
        let captures = self.captures.lock().unwrap();
        let running = captures.iter().filter_map(|c| c.life.upgrade());
        running.map(|l| *l.cursor.lock().unwrap()).collect()
    }

    /// Pictures a second asked of the capture started last.
    fn fps(&self) -> u32 {
        self.shape().fps
    }

    /// What the capture started last is asked for now.
    pub(super) fn shape(&self) -> Shape {
        *self.last().shape.lock().unwrap()
    }

    pub(super) fn video(&self) -> Video {
        *self.last().video.lock().unwrap()
    }

    fn last(&self) -> Arc<Life> {
        let captures = self.captures.lock().unwrap();
        captures.last().unwrap().life.upgrade().unwrap()
    }

    /// What each capture so far was started for, and whether it runs.
    pub(super) fn outputs(&self) -> Vec<(Output, bool)> {
        let captures = self.captures.lock().unwrap();
        let one = |c: &Captured| (c.request.output, c.life.strong_count() > 0);
        captures.iter().map(one).collect()
    }

    /// The capture with this number, from 0, gives a picture that is video.
    pub(super) fn ready_of(&self, capture: usize, key: bool, size: Size) {
        let picture = Encoded {
            bytes: vec![0; 1000],
            key,
            size,
            at: std::time::Instant::now(),
            repeat: false,
            encoding: Duration::ZERO,
            skipped: 0,
            captured: 0,
        };
        (self.captures.lock().unwrap()[capture].tell)(Event::Encoded(picture));
    }
}

pub(super) const SHARE: ScreenShare = ScreenShare {
    source: ScreenSource::Screen { monitor: 1 },
    quality: ShareQuality::High,
    mode: ShareMode::Detail,
    fps: 30,
    cursor: true,
    copy: false,
    test: None,
};

const FULL_HD: PictureSize = PictureSize {
    width: 1920,
    height: 1080,
};

pub(super) const SPEC: VideoSpec = VideoSpec {
    screen: Some(ShareMode::Detail),
    format: VideoFormat::Vp8,
    maker: Maker::Software,
    size: FULL_HD,
    fps: 30,
    bitrate: 3_000_000,
    copies: Copies::Off,
    test: None,
};

pub(super) fn share(h: &Harness, owner: VoiceOwner, share: Option<ScreenShare>) {
    h.submit(VoiceDirective::ShareScreen { owner, share });
}

/// What the rooms were asked about own videos.
pub(super) fn asked(script: &Script) -> Vec<Log> {
    let about = |l: &Log| {
        matches!(
            l,
            Log::PublishVideo { .. } | Log::ChangeVideo { .. } | Log::WithdrawVideo { .. }
        )
    };
    script.log().into_iter().filter(about).collect()
}

pub(super) const fn publish(room: u64, spec: VideoSpec) -> Log {
    Log::PublishVideo { room, spec }
}

pub(super) const fn change(room: u64, spec: VideoSpec) -> Log {
    Log::ChangeVideo { room, spec }
}

pub(super) const fn withdraw(room: u64) -> Log {
    Log::WithdrawVideo { room }
}

/// What is told when a share ends by itself.
fn off(why: &str) -> [String; 2] {
    [
        format!("error:ScreenShare({why})"),
        "ScreenShare(Off)".into(),
    ]
}

pub(super) async fn told(h: &mut Harness, owner: VoiceOwner) -> Vec<String> {
    let mut out = h.outputs(owner).await;
    out.retain(|o| o.contains("ScreenShare"));
    out
}

pub(super) fn sent(script: &Script, room: u64) -> usize {
    script.pictures.lock().unwrap().remove(&room).unwrap_or(0)
}

/// A call in which the first screen is shared.
pub(super) async fn on_air() -> (Harness, VoiceOwner) {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    // Nothing is published for a window that may be gone.
    assert_eq!(asked(&h.script), []);
    h.screens.picture(1920, 1080);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    assert_eq!(asked(&h.script), [publish(1, SPEC)]);
    (h, a)
}

pub(super) const FIRST: SourceId = SourceId::Screen { monitor: 1 };

#[tokio::test(start_paused = true)]
async fn a_screen_is_sent_and_shown_to_the_user_until_it_is_stopped() {
    let (mut h, a) = on_air().await;
    let tile = h.engine.video().open(
        a.session_id,
        VideoSource {
            user: uid(ME),
            kind: VideoKind::Screen,
        },
    );
    tile.show(Some(FULL_HD));
    h.settle().await;
    // The window's own size changes: the same track goes on.
    for _ in 0..500 {
        h.screens.picture(1280, 960);
        if tile.state() == VideoState::Showing {
            break;
        }
        tokio::task::spawn_blocking(|| std::thread::sleep(Duration::from_millis(10)))
            .await
            .unwrap();
    }
    assert_eq!(tile.state(), VideoState::Showing);
    // The tile can show it before the engine looked at the new size (G-659).
    h.settle().await;
    assert!(sent(&h.script, 1) > 0);

    share(&h, a, None);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Off)"]);
    assert_eq!(h.screens.captures(), [(FIRST, None)]);
    // What the ending capture still gives goes nowhere.
    h.screens.picture(1920, 1080);
    assert_eq!(sent(&h.script, 1), 0);
    assert_ne!(tile.state(), VideoState::Showing);
    let log = asked(&h.script);
    assert_eq!(
        (log.first(), log.last()),
        (Some(&publish(1, SPEC)), Some(&withdraw(1)))
    );
    assert_eq!(log.len(), 3, "one publication, of two sizes");
    h.engine.close().await;
}

/// Viewers keep the picture they watch: only another format, or a copy the user
/// switches on or off, takes a new publication.
#[tokio::test(start_paused = true)]
async fn another_quality_window_or_limit_goes_on_in_the_same_publication() {
    let (mut h, a) = on_air().await;
    let motion = ScreenShare {
        quality: ShareQuality::Medium,
        mode: ShareMode::Motion,
        fps: 60,
        ..SHARE
    };
    share(&h, a, Some(motion));
    h.settle().await;
    assert_eq!(h.screens.captures(), [(FIRST, Some(720))], "still that one");
    let faster = VideoSpec {
        screen: Some(ShareMode::Motion),
        fps: 60,
        bitrate: 4_500_000,
        ..SPEC
    };
    let mut want = vec![publish(1, SPEC), change(1, faster)];
    assert_eq!(asked(&h.script), want);
    assert_eq!(sent(&h.script, 1), 0);

    let window = ScreenSource::Window {
        window: 7,
        process: 9,
    };
    let window = ScreenShare {
        source: window,
        ..motion
    };
    share(&h, a, Some(window));
    h.settle().await;
    // It gives nothing yet: the screen before it is off the air all the same.
    assert_eq!(sent(&h.script, 1), 1, "a black picture");
    // The encoder may have dropped that one.
    for _ in 0..3 {
        tokio::time::advance(Duration::from_millis(500)).await;
        h.settle().await;
        assert_eq!(sent(&h.script, 1), 1, "another one");
    }
    h.screens.picture(800, 600);
    h.settle().await;
    let source = SourceId::Window {
        window: 7,
        process: 9,
    };
    assert_eq!(h.screens.captures(), [(FIRST, None), (source, Some(720))]);
    assert_eq!(sent(&h.script, 1), 1);
    let small = VideoSpec {
        size: PictureSize {
            width: 800,
            height: 600,
        },
        ..faster
    };
    want.push(change(1, small));
    assert_eq!(asked(&h.script), want);

    // Beside the camera, the server's limit is shared; alone it is not.
    let capped = |bitrate| VideoSpec { bitrate, ..small };
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: capped_at(4_000_000),
    });
    h.settle().await;
    h.submit(VoiceDirective::SetCamera { owner: a, on: true });
    h.settle().await;
    want.extend([change(1, capped(4_000_000)), change(1, capped(3_000_000))]);
    assert_eq!(asked(&h.script)[..want.len()], want);
    h.submit(VoiceDirective::SetCamera {
        owner: a,
        on: false,
    });
    h.settle().await;
    assert_eq!(told(&mut h, a).await, [""; 0], "it stayed on");

    // A copy beside it: the old track goes first, and the media server gets
    // the time to say so.
    let before = asked(&h.script).len();
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: capped_at(0),
    });
    share(
        &h,
        a,
        Some(ScreenShare {
            copy: true,
            ..window
        }),
    );
    h.settle().await;
    let last = asked(&h.script).split_off(before);
    assert_eq!(last, [change(1, small), withdraw(1)]);
    tokio::time::advance(Duration::from_millis(400)).await;
    h.settle().await;
    assert_eq!(asked(&h.script).len(), before + 2);
    tokio::time::advance(Duration::from_millis(100)).await;
    let state = told(&mut h, a).await;
    assert_eq!(state, ["ScreenShare(Starting)", "ScreenShare(On)"]);
    let copies = VideoSpec {
        copies: Copies::On,
        ..small
    };
    assert_eq!(asked(&h.script).last(), Some(&publish(1, copies)));
    h.engine.close().await;
}

/// A connection made anew publishes the video as it was at first, and a change
/// can fail: neither is left at that.
#[tokio::test(start_paused = true)]
async fn a_change_that_got_lost_is_made_again() {
    let (h, a) = on_air().await;
    h.script.video_stuck.store(true, Ordering::SeqCst);
    let smooth = ScreenShare { fps: 60, ..SHARE };
    share(&h, a, Some(smooth));
    h.settle().await;
    let faster = VideoSpec {
        fps: 60,
        bitrate: 4_050_000,
        ..SPEC
    };
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    let mut want = vec![publish(1, SPEC), change(1, faster), change(1, faster)];
    assert_eq!(asked(&h.script), want);
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.settle().await;
    want.push(change(1, faster));
    assert_eq!(asked(&h.script), want);
    h.engine.close().await;
}

/// Stopped while it is being published: what comes of that is withdrawn.
#[tokio::test(start_paused = true)]
async fn a_share_stopped_too_early_is_withdrawn() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    let gate = h.script.hold_video();
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.picture(1920, 1080);
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1, SPEC)]);
    share(&h, a, None);
    h.settle().await;
    assert_eq!(h.screens.captures(), [(FIRST, None)]);
    gate.send(true).unwrap();
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1, SPEC), withdraw(1)]);
    assert_eq!(sent(&h.script, 1), 0);
    assert_eq!(
        told(&mut h, a).await,
        ["ScreenShare(Starting)", "ScreenShare(Off)"]
    );
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_share_that_cannot_be_published_ends_after_some_tries() {
    let mut h = Harness::new();
    for _ in 0..MAX_PUBLISH_TRIES {
        h.script.hold_video().send(false).unwrap();
    }
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.picture(1920, 1080);
    for tries in 1..=MAX_PUBLISH_TRIES as usize {
        h.settle().await;
        assert_eq!(asked(&h.script).len(), tries);
        tokio::time::advance(Duration::from_secs(8)).await;
    }
    let mut want = vec!["ScreenShare(Starting)".to_owned()];
    want.extend(off("NotSent"));
    assert_eq!(told(&mut h, a).await, want);
    assert_eq!(h.screens.captures(), [(FIRST, None)]);
    h.engine.close().await;
}

/// Leaving, or closing the app, ends the capture at once, also when the room
/// takes long to close.
#[tokio::test(start_paused = true)]
async fn the_capture_ends_before_the_room_is_closed() {
    let (h, _) = on_air().await;
    let gate = h.script.hold_close();
    let engine = h.engine.clone();
    let closing = tokio::spawn(async move { engine.close().await });
    h.settle().await;
    assert_eq!(h.screens.captures(), [(FIRST, None)]);
    h.screens.picture(1920, 1080);
    assert_eq!(sent(&h.script, 1), 0);
    gate.send(()).unwrap();
    closing.await.unwrap();
}

/// Where nobody may share a screen, none is captured.
#[tokio::test(start_paused = true)]
async fn nothing_is_captured_without_the_right_to_share() {
    let mut h = Harness::new();
    h.script.screen_refused.store(true, Ordering::SeqCst);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    share(&h, a, Some(SHARE));
    let mut out = told(&mut h, a).await;
    out.retain(|o| o != "ScreenShare(Off)");
    assert_eq!(out, ["error:ScreenShare(NotAllowed)"]);
    assert_eq!(h.screens.captures(), []);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_share_comes_back_in_the_next_room() {
    let (mut h, a) = on_air().await;
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    tokio::time::advance(Duration::from_secs(5)).await;
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    h.screens.picture(1920, 1080);
    assert_eq!(sent(&h.script, 2), 1);
    assert_eq!(asked(&h.script), [publish(1, SPEC), publish(2, SPEC)]);
    assert_eq!(h.screens.captures().len(), 1, "captured once");
    h.submit(VoiceDirective::Disconnect {
        owner: a,
        reason: DisconnectReason::UserLeft,
    });
    h.settle().await;
    assert_eq!(h.screens.captures(), [(FIRST, None)]);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_share_that_cannot_go_on_stops_with_its_reason_and_can_be_tried_again() {
    let (mut h, a) = on_air().await;
    h.screens.tell(Event::Ended(ScreenProblem::Gone));
    assert_eq!(told(&mut h, a).await, off("Gone"));
    assert_eq!(asked(&h.script).last(), Some(&withdraw(1)));

    share(&h, a, Some(SHARE));
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    tokio::time::advance(Duration::from_millis(500)).await;
    h.screens.picture(1920, 1080);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    let rights = Rights {
        screen: false,
        ..Rights::ALL
    };
    h.script.signal(1, RoomSignal::Rights(rights)).await;
    assert_eq!(told(&mut h, a).await, off("NotAllowed"));
    h.script.signal(1, RoomSignal::Rights(Rights::ALL)).await;
    h.settle().await;

    // One that does not even start.
    let gone = ScreenShare {
        source: ScreenSource::Screen { monitor: 0 },
        ..SHARE
    };
    share(&h, a, Some(gone));
    let out = told(&mut h, a).await;
    assert_eq!(out.last().unwrap(), &off("Gone")[0]);
    h.engine.close().await;
}

/// A computer that slept: its clock jumped, and the thread is there again at
/// the next look. One that hangs in the driver is not.
#[tokio::test(start_paused = true)]
async fn only_a_capture_that_stays_silent_is_given_up() {
    let (mut h, a) = on_air().await;
    let silent = h.screens.silent.clone();
    let after = async |h: &mut Harness, silence: u64, secs| {
        *silent.lock().unwrap() = Duration::from_secs(silence);
        tokio::time::sleep(Duration::from_secs(secs)).await;
        told(h, a).await
    };
    assert_eq!(after(&mut h, 3600, 2).await, [""; 0]);
    assert_eq!(after(&mut h, 0, 6).await, [""; 0]);
    let out = after(&mut h, 5, 5).await;
    assert_eq!(out, off("Stopped"));

    // One that never showed anything did not stop.
    share(&h, a, Some(SHARE));
    h.settle().await;
    told(&mut h, a).await;
    h.screens.tell(Event::Ended(ScreenProblem::Failed));
    assert_eq!(told(&mut h, a).await, off("Failed"));
    h.engine.close().await;
}

/// With nobody watching for a while, two pictures a second go out in the same
/// publication, and all of them again once somebody watches. The capture goes
/// on at full speed only for the user's own tile.
#[tokio::test(start_paused = true)]
async fn a_screen_that_nobody_watches_rests() {
    async fn sent_in_a_second(h: &Harness) -> usize {
        sent(&h.script, 1);
        for _ in 0..25 {
            h.screens.picture(1920, 1080);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        sent(&h.script, 1)
    }
    let (mut h, a) = on_air().await;
    let watched = |h: &Harness, watched| {
        h.submit(VoiceDirective::ScreenWatched { owner: a, watched });
    };
    watched(&h, false);
    tokio::time::sleep(Duration::from_secs(19)).await;
    // Said again, as after a lost connection: the time goes on.
    watched(&h, false);
    h.settle().await;
    assert_eq!((h.screens.fps(), sent_in_a_second(&h).await), (30, 25));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.screens.fps(), 2);
    let few = sent_in_a_second(&h).await;
    assert!((2..=3).contains(&few), "{few}");

    let tile = h.engine.video().open(
        a.session_id,
        VideoSource {
            user: uid(ME),
            kind: VideoKind::Screen,
        },
    );
    tile.show(Some(FULL_HD));
    h.settle().await;
    assert_eq!(h.screens.fps(), 30);
    let few = sent_in_a_second(&h).await;
    assert!((2..=3).contains(&few), "{few}");
    drop(tile);
    h.settle().await;
    assert_eq!(h.screens.fps(), 2);

    watched(&h, true);
    h.settle().await;
    assert_eq!((h.screens.fps(), sent_in_a_second(&h).await), (30, 25));
    // Gone and back within the time: nothing changes.
    watched(&h, false);
    tokio::time::sleep(Duration::from_secs(12)).await;
    watched(&h, true);
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert_eq!((h.screens.fps(), sent_in_a_second(&h).await), (30, 25));
    assert_eq!(asked(&h.script), [publish(1, SPEC)], "one publication");
    assert_eq!(told(&mut h, a).await, [""; 0]);

    // The next share has the whole time again.
    watched(&h, false);
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!(h.screens.fps(), 2);
    share(&h, a, None);
    h.settle().await;
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.picture(1920, 1080);
    h.settle().await;
    assert_eq!(h.screens.fps(), 30);
    tokio::time::sleep(Duration::from_secs(20)).await;
    h.settle().await;
    assert_eq!(h.screens.fps(), 2);
    h.engine.close().await;
}

/// What the desktop asks about.
pub(super) fn desktop(ask: u32) -> ScreenShare {
    ScreenShare {
        source: ScreenSource::Desktop { ask },
        ..SHARE
    }
}

const fn portal(ask: u32) -> SourceId {
    SourceId::Portal { ask }
}

pub(super) fn sound(h: &Harness, owner: VoiceOwner) {
    h.submit(VoiceDirective::ShareSound {
        owner,
        sound: SharedSound::Stream,
        target: Some(SoundTarget::App(SoundAppId {
            process: 1,
            program: Arc::from("player"),
        })),
    });
}

/// Nothing of this computer is heard before the user picked what to share,
/// and a no ends the share.
#[tokio::test(start_paused = true)]
async fn the_sound_waits_for_what_the_user_picks_in_the_desktop() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    sound(&h, a);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    assert_eq!(h.apps.captures().len(), 0);
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    assert_eq!(told(&mut h, a).await, off("Declined"));
    assert_eq!(h.apps.captures().len(), 0);
    share(&h, a, Some(desktop(2)));
    sound(&h, a);
    told(&mut h, a).await;
    assert_eq!(h.apps.captures().len(), 0);
    h.screens.picture(1920, 1080);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    assert_eq!(h.apps.captures().len(), 1);
    h.engine.close().await;
}

/// Without a picture there is no sound either: when the question fails, and
/// when the user stops the share before they answered it.
#[tokio::test(start_paused = true)]
async fn a_share_that_never_began_is_not_heard() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    sound(&h, a);
    told(&mut h, a).await;
    h.screens.tell(Event::Ended(ScreenProblem::Unsupported));
    assert_eq!(told(&mut h, a).await, off("Unsupported"));

    share(&h, a, Some(desktop(2)));
    sound(&h, a);
    told(&mut h, a).await;
    share(&h, a, None);
    h.settle().await;
    sound(&h, a);
    h.settle().await;
    assert_eq!(h.apps.captures().len(), 0);
    h.engine.close().await;
}

/// Edge case: the user is asked for something else to share while the first
/// goes on. Without an answer and after a no nothing changes, and a question
/// that fails is told.
#[tokio::test(start_paused = true)]
async fn a_share_goes_on_while_the_desktop_asks_for_another() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    told(&mut h, a).await;
    h.screens.picture(1920, 1080);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    let running = Some(1080);

    share(&h, a, Some(desktop(2)));
    assert_eq!(told(&mut h, a).await, [""; 0]);
    let both = [(portal(1), running), (portal(2), running)];
    assert_eq!(h.screens.captures(), both);
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    assert_eq!(told(&mut h, a).await, [""; 0]);
    let first = [(portal(1), running), (portal(2), None)];
    assert_eq!(h.screens.captures(), first);

    // Another quality is for the one that goes on, without a question.
    let low = ScreenShare {
        quality: ShareQuality::Low,
        ..desktop(2)
    };
    share(&h, a, Some(low));
    h.settle().await;
    assert_eq!(
        h.screens.captures(),
        [(portal(1), Some(720)), (portal(2), None)]
    );

    // A yes: the first ends once the other one shows something. Until then it
    // follows what is chosen.
    share(&h, a, Some(desktop(5)));
    h.settle().await;
    assert_eq!(h.screens.captures()[0], (portal(1), running));
    h.screens.tell(Event::Ended(ScreenProblem::Failed));
    let (picked, kept) = (desktop(5).source, desktop(2).source);
    let kept =
        format!("error:ScreenShareKept {{ picked: {picked:?}, kept: {kept:?}, declined: false }}");
    assert_eq!(told(&mut h, a).await, [kept]);
    assert_eq!(
        h.screens.captures()[0],
        (portal(1), Some(720)),
        "as it was before"
    );
    share(&h, a, Some(desktop(3)));
    h.settle().await;
    h.screens.picture(1920, 1080);
    assert_eq!(told(&mut h, a).await, [""; 0]);
    assert_eq!(h.screens.captures()[0], (portal(1), None));
    assert_eq!(h.screens.captures()[3], (portal(3), running));

    // Stopped with a question open, both end.
    share(&h, a, Some(desktop(4)));
    h.settle().await;
    share(&h, a, None);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Off)"]);
    assert!(h.screens.captures().iter().all(|c| c.1.is_none()));
    h.engine.close().await;
}
