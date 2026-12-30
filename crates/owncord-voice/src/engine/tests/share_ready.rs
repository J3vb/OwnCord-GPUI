//! A shared screen that the graphics card makes video of.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{ScreenShare, ScreenSource, VideoFormat, VideoRules, VideoSettings};

use super::super::video_format::DOWN_AFTER;
use super::share_screen::{
    SHARE, SPEC, asked, change, desktop, publish, sent, share, told, withdraw,
};
use super::*;
use crate::room::Maker;
use crate::screen::{Event, Output, ScreenProblem, Size, SourceId};

const READY: VideoSpec = VideoSpec {
    format: VideoFormat::H264,
    maker: Maker::Ready,
    ..SPEC
};

const FULL_HD: Size = Size {
    width: 1920,
    height: 1080,
};

const TICK: Duration = Duration::from_millis(16);

/// Lets what the call asks reach the encoder.
async fn ticks(h: &Harness, count: u32) {
    for _ in 0..count {
        tokio::time::advance(TICK).await;
        h.settle().await;
    }
}

/// The ready-made pictures that went out since the last question.
fn ready(h: &Harness) -> Vec<(u64, bool)> {
    std::mem::take(&mut *h.script.ready.lock().unwrap())
}

fn harness() -> Harness {
    let h = Harness::new();
    h.screens.makes_video.store(true, Ordering::SeqCst);
    h
}

/// A call in which the graphics card's video of the first screen goes out.
async fn on_air() -> (Harness, VoiceOwner) {
    let mut h = harness();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.ready_of(0, true, FULL_HD);
    let started = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, started);
    assert_eq!(asked(&h.script), [publish(1, READY)]);
    assert_eq!(h.screens.outputs(), [(Output::Video, true)]);
    (h, a)
}

/// The keyframe that began the video was gone before the track was there.
#[tokio::test(start_paused = true)]
async fn nothing_goes_out_before_a_keyframe_which_is_asked_for() {
    let (h, _) = on_air().await;
    h.screens.ready_of(0, false, FULL_HD);
    assert_eq!(ready(&h), []);
    ticks(&h, 2).await;
    assert_eq!(h.screens.video().keyframes, 1);
    // One that was under way comes first.
    h.screens.ready_of(0, false, FULL_HD);
    h.screens.ready_of(0, true, FULL_HD);
    h.screens.ready_of(0, false, FULL_HD);
    assert_eq!(ready(&h), [(1, true), (1, false)]);
    ticks(&h, 100).await;
    assert_eq!(h.screens.video().keyframes, 1, "it came");

    // The track missed one: those after it are of no use.
    h.script.ready_refused.store(true, Ordering::SeqCst);
    h.screens.ready_of(0, false, FULL_HD);
    h.script.ready_refused.store(false, Ordering::SeqCst);
    h.screens.ready_of(0, false, FULL_HD);
    assert_eq!(ready(&h), []);
    ticks(&h, 2).await;
    assert_eq!(h.screens.video().keyframes, 2);
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn what_the_call_asks_reaches_the_encoder() {
    let (h, a) = on_air().await;
    h.screens.ready_of(0, true, FULL_HD);
    ticks(&h, 2).await;
    assert_eq!(h.screens.shape().bitrate, 3_000_000);
    *h.script.asks.lock().unwrap() = Asks {
        keyframe: true,
        bitrate: Some(1_200_000),
    };
    ticks(&h, 2).await;
    assert_eq!(h.screens.shape().bitrate, 1_200_000);
    assert_eq!(h.screens.video().keyframes, 1);
    // The server's limit counts too, also for what libwebrtc does not make.
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: VideoRules {
            cap: 900_000,
            ..VideoRules::default()
        },
    });
    h.settle().await;
    ticks(&h, 2).await;
    assert_eq!(h.screens.shape().bitrate, 900_000);
    let capped = VideoSpec {
        bitrate: 900_000,
        ..READY
    };
    let want = [publish(1, READY), change(1, capped)];
    assert_eq!(asked(&h.script), want);
    h.engine.close().await;
}

/// The user sees nothing of it, and the share goes on in the other way.
#[tokio::test(start_paused = true)]
async fn a_card_that_makes_no_video_gives_pictures_instead() {
    let mut h = harness();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.tell(Event::Ended(ScreenProblem::NoEncoder));
    h.settle().await;
    let both = [(Output::Video, false), (Output::Pictures, true)];
    assert_eq!(h.screens.outputs(), both);
    h.screens.picture(1920, 1080);
    let started = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, started);
    assert_eq!(asked(&h.script), [publish(1, SPEC)]);

    // Another screen of this share does not try it again; the next share does.
    let other = ScreenShare {
        source: ScreenSource::Screen { monitor: 2 },
        ..SHARE
    };
    share(&h, a, Some(other));
    h.settle().await;
    assert_eq!(h.screens.outputs().last(), Some(&(Output::Pictures, true)));
    share(&h, a, None);
    h.settle().await;
    share(&h, a, Some(SHARE));
    h.settle().await;
    assert_eq!(h.screens.outputs().last(), Some(&(Output::Video, true)));
    h.engine.close().await;
}

/// The engine is still at it when the card says so.
#[tokio::test(start_paused = true)]
async fn a_card_that_says_so_at_once_gives_pictures_too() {
    let mut h = harness();
    h.screens.no_encoder.store(true, Ordering::SeqCst);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    h.settle().await;
    let both = [(Output::Video, false), (Output::Pictures, true)];
    assert_eq!(h.screens.outputs(), both);
    h.screens.picture(1920, 1080);
    let started = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, started, "no error");
    h.engine.close().await;
}

/// The user picked another screen, which the card makes no video of.
#[tokio::test(start_paused = true)]
async fn another_source_the_card_cannot_do_is_shared_all_the_same() {
    let (mut h, a) = on_air().await;
    h.screens.no_encoder.store(true, Ordering::SeqCst);
    let other = ScreenShare {
        source: ScreenSource::Screen { monitor: 2 },
        ..SHARE
    };
    share(&h, a, Some(other));
    h.settle().await;
    let last = h.screens.captures().last().map(|(source, _)| *source);
    assert_eq!(last, Some(SourceId::Screen { monitor: 2 }));
    assert_eq!(h.screens.outputs().last(), Some(&(Output::Pictures, true)));
    h.screens.picture(1920, 1080);
    h.settle().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    h.settle().await;
    let want = [publish(1, READY), withdraw(1), publish(1, SPEC)];
    assert_eq!(asked(&h.script), want);
    let again = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, again, "no error");
    h.engine.close().await;
}

/// It breaks while it runs: the track goes, and one with pictures follows.
#[tokio::test(start_paused = true)]
async fn an_encoder_that_breaks_is_replaced_while_the_share_goes_on() {
    let (mut h, a) = on_air().await;
    h.screens.tell(Event::Ended(ScreenProblem::NoEncoder));
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1, READY), withdraw(1)]);
    h.screens.picture(1920, 1080);
    h.settle().await;
    tokio::time::advance(Duration::from_millis(500)).await;
    h.settle().await;
    let want = [publish(1, READY), withdraw(1), publish(1, SPEC)];
    assert_eq!(asked(&h.script), want);
    let again = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, again, "no error");
    h.screens.picture(1920, 1080);
    assert!(sent(&h.script, 1) > 0);
    h.engine.close().await;
}

/// Somebody joins who shows no H.264, and the backup copy is switched on: both
/// need libwebrtc's own encoders.
#[tokio::test(start_paused = true)]
async fn a_viewer_without_the_format_or_a_copy_takes_the_other_way() {
    let (h, a) = on_air().await;
    h.submit(signal(a, VoiceInboundEvent::State(participant(3))));
    let vp8 = PeerAnnounce {
        user: uid(3),
        public_key: "".into(),
        signature: "".into(),
        identity_public_key: None,
        video_decode: vec!["vp8".into()],
        key_slots: true,
        bound_offers: true,
    };
    h.submit(signal(a, VoiceInboundEvent::Announce(vp8)));
    h.settle().await;
    assert_eq!(h.screens.outputs(), [(Output::Video, true)]);
    tokio::time::advance(DOWN_AFTER).await;
    h.settle().await;
    let both = [(Output::Video, false), (Output::Pictures, true)];
    assert_eq!(h.screens.outputs(), both);
    assert_eq!(asked(&h.script), [publish(1, READY), withdraw(1)]);
    h.engine.close().await;

    let (h, a) = on_air().await;
    let copy = ScreenShare {
        copy: true,
        ..SHARE
    };
    share(&h, a, Some(copy));
    h.settle().await;
    assert_eq!(h.screens.outputs(), both, "at once");
    assert_eq!(asked(&h.script), [publish(1, READY), withdraw(1)]);
    h.engine.close().await;
}

/// The user picks the format of their video themselves.
#[tokio::test(start_paused = true)]
async fn another_format_than_the_cards_is_made_by_libwebrtc() {
    for (format, output) in [
        (VideoFormat::Vp8, Output::Pictures),
        (VideoFormat::H264, Output::Video),
    ] {
        let h = harness();
        let a = owner(1);
        let settings = VideoSettings {
            format: Some(format),
            ..VideoSettings::default()
        };
        h.submit(VoiceDirective::SetVideo(settings));
        h.start(a, KeyRole::Holder);
        share(&h, a, Some(SHARE));
        h.settle().await;
        assert_eq!(h.screens.outputs(), [(output, true)]);
        h.engine.close().await;
    }
}

/// Another source that gives nothing: nobody goes on seeing the one before.
/// There is no black to send, so the track goes.
#[tokio::test(start_paused = true)]
async fn a_source_that_shows_nothing_takes_the_track_away() {
    let (h, a) = on_air().await;
    let window = ScreenShare {
        source: ScreenSource::Window {
            window: 7,
            process: 9,
        },
        ..SHARE
    };
    share(&h, a, Some(window));
    h.settle().await;
    ready(&h);
    h.screens.ready_of(0, true, FULL_HD);
    assert_eq!(ready(&h), [], "the one before is off the air");
    assert_eq!(asked(&h.script), [publish(1, READY)], "one may come soon");
    tokio::time::advance(Duration::from_millis(500)).await;
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1, READY), withdraw(1)]);
    tokio::time::advance(Duration::from_secs(1)).await;
    h.settle().await;
    let small = Size {
        width: 800,
        height: 600,
    };
    h.screens.ready_of(1, true, small);
    h.settle().await;
    let spec = VideoSpec {
        size: PictureSize {
            width: 800,
            height: 600,
        },
        ..READY
    };
    let want = [publish(1, READY), withdraw(1), publish(1, spec)];
    assert_eq!(asked(&h.script), want);
    h.engine.close().await;
}

/// One that gives a picture soon goes on in the same track, from its own
/// first keyframe.
#[tokio::test(start_paused = true)]
async fn another_source_goes_on_in_the_same_track() {
    let (h, a) = on_air().await;
    h.screens.ready_of(0, true, FULL_HD);
    let other = ScreenShare {
        source: ScreenSource::Screen { monitor: 2 },
        ..SHARE
    };
    share(&h, a, Some(other));
    h.settle().await;
    ready(&h);
    // The track gets it before the engine looked, or after: both are fine,
    // as long as it begins with a keyframe.
    h.screens.ready_of(1, true, FULL_HD);
    h.settle().await;
    h.screens.ready_of(1, false, FULL_HD);
    ticks(&h, 2).await;
    h.screens.ready_of(1, true, FULL_HD);
    h.screens.ready_of(1, false, FULL_HD);
    let got = ready(&h);
    assert_eq!(got.first(), Some(&(1, true)));
    assert_eq!(got.last(), Some(&(1, false)));
    assert_eq!(asked(&h.script), [publish(1, READY)]);
    assert_eq!(
        h.screens.outputs(),
        [(Output::Video, false), (Output::Video, true)]
    );
    h.engine.close().await;
}

/// Nobody watches: the encoder rests at the size and rate it had. The user's
/// own small pictures are made only while they look.
#[tokio::test(start_paused = true)]
async fn it_rests_while_nobody_watches_and_shows_the_user_only_when_they_look() {
    let (h, a) = on_air().await;
    h.submit(VoiceDirective::ScreenWatched {
        owner: a,
        watched: false,
    });
    h.settle().await;
    let before = h.screens.video();
    assert!(!before.rests && !before.preview);
    tokio::time::advance(Duration::from_secs(20)).await;
    h.settle().await;
    assert!(h.screens.video().rests);
    assert_eq!(h.screens.shape().fps, 30);
    let me = VideoSource {
        user: uid(ME),
        kind: VideoKind::Screen,
    };
    let tile = h.engine.video().open(a.session_id, me);
    tile.show(Some(PictureSize {
        width: 320,
        height: 180,
    }));
    h.settle().await;
    assert!(h.screens.video().preview);
    // They say nothing of the size that goes out, and do not go out.
    let before = asked(&h.script);
    h.screens.picture(1280, 720);
    h.settle().await;
    assert_eq!((asked(&h.script), sent(&h.script, 1)), (before, 0));
    drop(tile);
    h.submit(VoiceDirective::ScreenWatched {
        owner: a,
        watched: true,
    });
    h.settle().await;
    assert!(!h.screens.video().rests);
    assert!(!h.screens.video().preview);
    h.engine.close().await;
}

/// The connection was made anew: whoever watches needs a whole picture.
#[tokio::test(start_paused = true)]
async fn a_connection_made_anew_gets_a_keyframe() {
    let (h, _) = on_air().await;
    h.screens.ready_of(0, true, FULL_HD);
    ticks(&h, 40).await;
    let before = h.screens.video().keyframes;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.settle().await;
    ready(&h);
    h.screens.ready_of(0, false, FULL_HD);
    assert_eq!(ready(&h), []);
    ticks(&h, 40).await;
    assert_eq!(h.screens.video().keyframes, before + 1);
    h.engine.close().await;
}

/// Its estimate begins low and climbs, which says nothing of what fits.
#[tokio::test(start_paused = true)]
async fn a_connection_made_anew_gets_time_before_the_picture_shrinks() {
    let (h, _) = on_air().await;
    h.screens.ready_of(0, true, FULL_HD);
    ticks(&h, 400).await;
    let before = h.screens.shape();
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.settle().await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    h.settle().await;
    h.script.asks.lock().unwrap().bitrate = Some(300_000);
    ticks(&h, 250).await;
    let shape = h.screens.shape();
    assert_eq!((shape.max, shape.fps), (before.max, before.fps));
    h.engine.close().await;
}

/// Going from video to pictures takes another capture, which would ask the
/// user a second time.
#[tokio::test(start_paused = true)]
async fn what_the_user_picks_in_the_systems_dialog_is_asked_for_once() {
    let mut h = harness();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    h.settle().await;
    h.screens.picture(1920, 1080);
    let started = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, started);
    let copy = ScreenShare {
        copy: true,
        ..desktop(1)
    };
    share(&h, a, Some(copy));
    h.settle().await;
    assert_eq!(h.screens.outputs(), [(Output::Pictures, true)]);
    h.engine.close().await;
}

/// Edge case: the card's video goes on while the dialog is open and after a
/// no, and makes way once the user picked something.
#[tokio::test(start_paused = true)]
async fn the_cards_video_goes_on_while_the_system_asks_for_another_source() {
    let (mut h, a) = on_air().await;
    share(&h, a, Some(desktop(1)));
    h.settle().await;
    let both = [(Output::Video, true), (Output::Pictures, true)];
    assert_eq!(h.screens.outputs(), both);
    tokio::time::advance(Duration::from_secs(30)).await;
    h.settle().await;
    assert_eq!(asked(&h.script), [publish(1, READY)]);
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    h.settle().await;
    let first = [(Output::Video, true), (Output::Pictures, false)];
    assert_eq!(h.screens.outputs(), first);
    assert_eq!(asked(&h.script), [publish(1, READY)]);
    told(&mut h, a).await;

    share(&h, a, Some(desktop(2)));
    h.settle().await;
    h.screens.tell(Event::Picked { window: false });
    h.settle().await;
    h.screens.picture(1920, 1080);
    h.settle().await;
    tokio::time::advance(Duration::from_secs(1)).await;
    h.settle().await;
    let want = [publish(1, READY), withdraw(1), publish(1, SPEC)];
    assert_eq!(asked(&h.script), want);
    assert_eq!(h.screens.outputs().last(), Some(&(Output::Pictures, true)));
    assert_eq!(h.screens.outputs()[0], (Output::Video, false));
    h.engine.close().await;
}
