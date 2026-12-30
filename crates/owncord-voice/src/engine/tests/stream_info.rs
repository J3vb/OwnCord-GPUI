//! How a stream goes, for what shows it.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use livekit::webrtc::stats::QualityLimitationReason;
use owncord_voice_api::{StreamInfo, StreamLimit};

use super::super::task::READ_EVERY;
use super::share_screen::{SHARE, share};
use super::*;
use crate::room::{Layer, Sending};

fn screen(user: i64) -> VideoSource {
    VideoSource {
        user: uid(user),
        kind: VideoKind::Screen,
    }
}

fn counted(bytes: u64) -> StreamCounters {
    StreamCounters {
        id: "a".into(),
        bytes,
        codec: Some("VP8".into()),
        ..StreamCounters::default()
    }
}

impl Script {
    fn reads(&self) -> u64 {
        self.stream_reads.load(Ordering::SeqCst)
    }

    fn arrives(&self, source: VideoSource, bytes: u64) {
        let mut streams = self.streams.lock().unwrap();
        streams.insert(source, counted(bytes));
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_is_read_once_a_second_while_it_shows() {
    let h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.script.arrives(screen(5), 1_000_000);
    tokio::time::advance(READ_EVERY * 5).await;
    h.settle().await;
    assert_eq!(h.script.reads(), 0, "nothing shows it");

    let views = h.engine.video();
    let list = views.watch_info(a.session_id, screen(5));
    h.settle().await;
    assert_eq!(h.script.reads(), 1);
    assert_eq!(list.now().codec.as_deref(), Some("VP8"));
    h.script.arrives(screen(5), 1_725_000);
    tokio::time::advance(READ_EVERY / 2).await;
    // A second place, and one that closes and opens, read no more often.
    let window = views.watch_info(a.session_id, screen(5));
    drop(list);
    let list = views.watch_info(a.session_id, screen(5));
    h.settle().await;
    assert_eq!(h.script.reads(), 1);
    tokio::time::advance(READ_EVERY / 2).await;
    h.settle().await;
    assert_eq!(h.script.reads(), 2);
    assert_eq!(list.now().bps, Some(5_800_000));
    assert_eq!(window.now(), list.now());

    drop((list, window));
    h.settle().await;
    tokio::time::advance(READ_EVERY * 5).await;
    h.settle().await;
    assert_eq!(h.script.reads(), 2, "it shows no more");
    h.engine.close().await;
}

/// Edge case: the call loses its room, and the next one counts from zero.
#[tokio::test(start_paused = true)]
async fn a_stream_is_read_again_in_the_next_room() {
    let h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.script.arrives(screen(5), 1_000_000);
    let list = h.engine.video().watch_info(a.session_id, screen(5));
    h.settle().await;
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    tokio::time::advance(READ_EVERY).await;
    h.settle().await;
    assert_eq!(list.now(), StreamInfo::default(), "no room, no numbers");
    assert_eq!(h.script.reads(), 1);
    tokio::time::sleep(rejoin_delay(1)).await;
    h.settle().await;
    assert_eq!(h.script.joins(), [1, 2]);
    tokio::time::advance(READ_EVERY).await;
    h.settle().await;
    assert_eq!(list.now().codec.as_deref(), Some("VP8"));
    h.engine.close().await;
}

/// The reason goes by what the engine lets the screen send.
#[tokio::test(start_paused = true)]
async fn what_holds_the_users_own_screen_back_is_told() {
    let h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(SHARE));
    h.settle().await;
    h.screens.picture(1920, 1080);
    h.settle().await;
    let line = h.engine.video().watch_info(a.session_id, screen(ME));
    let mut bytes = 0;
    let mut second = async |target: u64, h: &Harness| {
        bytes += target / 8;
        let sending = Sending {
            layer: Layer::Largest,
            size: PictureSize {
                width: 1920,
                height: 1080,
            },
            fps: SHARE.fps,
            target,
            targets: target,
            encoding: Duration::ZERO,
            held_back: QualityLimitationReason::None,
            encoder: None,
            hardware: false,
            copies: Vec::new(),
        };
        *h.script.own_stream.lock().unwrap() = Some(StreamCounters {
            sending: Some(sending),
            ..counted(bytes)
        });
        tokio::time::advance(READ_EVERY).await;
        h.settle().await;
        line.now().limit
    };
    let most = crate::screen::bitrate(&SHARE);
    for _ in 0..5 {
        assert_eq!(second(most, &h).await, None);
    }
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: capped_at(most / 2),
    });
    h.settle().await;
    let mut limit = None;
    for _ in 0..5 {
        limit = second(most / 2, &h).await;
    }
    assert_eq!(limit, Some(StreamLimit::Server(most / 2)));
    for _ in 0..5 {
        limit = second(most / 8, &h).await;
    }
    assert_eq!(limit, Some(StreamLimit::Upload));
    h.submit(VoiceDirective::ScreenWatched {
        owner: a,
        watched: false,
    });
    h.settle().await;
    assert_eq!(second(0, &h).await, Some(StreamLimit::Unwatched));
    h.engine.close().await;
}
