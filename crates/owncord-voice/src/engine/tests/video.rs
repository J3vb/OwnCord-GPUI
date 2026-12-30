//! Remote video: what the room is asked for and what reaches the views.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::super::video::LESS_AFTER;
use super::*;
use crate::video::Frame;
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};

fn camera(user: i64) -> VideoSource {
    VideoSource {
        user: uid(user),
        kind: VideoKind::Camera,
    }
}

const TILE: PictureSize = PictureSize {
    width: 320,
    height: 192,
};

/// A room and what was asked of it, in source order.
type Asked = (u64, Vec<(VideoSource, Option<PictureSize>)>);

fn asked(script: &Script) -> Vec<Asked> {
    script
        .log()
        .into_iter()
        .filter_map(|l| match l {
            Log::Video { room, wanted } => {
                let mut wanted: Vec<_> = wanted.into_iter().collect();
                wanted.sort_by_key(|(source, _)| *source);
                Some((room, wanted))
            }
            _ => None,
        })
        .collect()
}

/// A remote video track whose decoded frames the test sends.
fn track(sid: &str, source: VideoSource) -> (RoomSignal, mpsc::Sender<Frame>) {
    let (tx, rx) = mpsc::channel::<Frame>(4);
    let frames =
        futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|v| (v, rx)) });
    let started = VideoSignal::Started {
        sid: Arc::from(sid),
        source,
        muted: false,
        frames: Box::pin(frames),
    };
    (RoomSignal::Video(started), tx)
}

fn white() -> Frame {
    let mut buffer = I420Buffer::new(640, 384);
    let (y, u, v) = buffer.data_mut();
    y.fill(235);
    u.fill(128);
    v.fill(128);
    VideoFrame::new(VideoRotation::VideoRotation0, Box::new(buffer))
}

async fn until(view: &owncord_voice_api::VideoView, state: VideoState) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while view.state() != state {
            view.changed().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("not {state:?} but {:?}", view.state()));
}

/// Everyone else in the call sends only what all announce, so the list
/// is the one the room side found, not a fixed one.
#[tokio::test(start_paused = true)]
async fn the_formats_this_client_can_show_are_announced() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    let announce = loop {
        let (text, kind) = h.next(a).await;
        if text == "announce" {
            break announce_of(ME, &kind);
        }
    };
    assert_eq!(announce.video_decode, ["vp8", "vp9"].map(Arc::from));
}

#[tokio::test(start_paused = true)]
async fn the_room_is_asked_for_what_the_open_views_show() {
    let mut h = Harness::new();
    let a = owner(1);
    let views = h.engine.video();
    let tile = views.open(a.session_id, camera(5));
    tile.show(Some(TILE));
    // Another server's call: not this room's.
    let other = views.open(SessionId::new(9).unwrap(), camera(6));
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    assert_eq!(asked(&h.script), [(1, vec![(camera(5), Some(TILE))])]);
    let second = views.open(a.session_id, camera(6));
    h.settle().await;
    assert_eq!(
        asked(&h.script)[1..],
        [(1, vec![(camera(5), Some(TILE)), (camera(6), None)])]
    );
    // A closed view ends its stream a moment later.
    drop((tile, other));
    h.settle().await;
    assert_eq!(asked(&h.script).len(), 2);
    tokio::time::sleep(LESS_AFTER).await;
    h.settle().await;
    assert_eq!(asked(&h.script)[2..], [(1, vec![(camera(6), None)])]);
    drop(second);
}

/// The call loses its room: the views wait, and the new room is asked
/// for the same sources again.
#[tokio::test(start_paused = true)]
async fn a_rejoined_room_is_asked_again() {
    let mut h = Harness::new();
    let a = owner(1);
    let tile = h.engine.video().open(a.session_id, camera(5));
    tile.show(Some(TILE));
    h.script.refused_video.lock().unwrap().push(camera(5));
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    assert_eq!(tile.state(), VideoState::Refused);
    h.script.refused_video.lock().unwrap().clear();
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    assert_eq!(tile.state(), VideoState::Waiting);
    tokio::time::sleep(rejoin_delay(1)).await;
    h.settle().await;
    let want = vec![(camera(5), Some(TILE))];
    assert_eq!(asked(&h.script), [(1, want.clone()), (2, want)]);
    assert_eq!(tile.state(), VideoState::Waiting);
}

#[tokio::test]
async fn a_received_track_reaches_its_view_until_it_ends() {
    let mut h = Harness::new();
    let a = owner(1);
    let tile = h.engine.video().open(a.session_id, camera(5));
    tile.show(Some(TILE));
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    let (started, frames) = track("TR_a", camera(5));
    h.script.signal(1, started).await;
    frames.send(white()).await.unwrap();
    until(&tile, VideoState::Showing).await;
    let picture = tile.take().unwrap();
    assert_eq!((picture.size, picture.bgra[0]), (TILE, 255));

    // Published again (a camera change): the new track takes over, and
    // the end of the old one changes nothing.
    let (started, again) = track("TR_b", camera(5));
    h.script.signal(1, started).await;
    until(&tile, VideoState::Waiting).await;
    h.script
        .signal(
            1,
            RoomSignal::Video(VideoSignal::Ended { sid: "TR_a".into() }),
        )
        .await;
    again.send(white()).await.unwrap();
    until(&tile, VideoState::Showing).await;
    assert!(frames.is_closed(), "the old track is no longer read");

    // Switched off and on by its sender.
    let muted = |muted| {
        let sid = "TR_b".into();
        RoomSignal::Video(VideoSignal::Muted { sid, muted })
    };
    h.script.signal(1, muted(true)).await;
    until(&tile, VideoState::Waiting).await;
    h.script.signal(1, muted(false)).await;
    h.settle().await;
    again.send(white()).await.unwrap();
    until(&tile, VideoState::Showing).await;

    h.submit(VoiceDirective::Disconnect {
        owner: a,
        reason: DisconnectReason::UserLeft,
    });
    until(&tile, VideoState::Waiting).await;
    assert!(tile.take().is_none());
    h.engine.close().await;
}

/// Whether each room was told to repair video.
fn repairs(script: &Script) -> Vec<(u64, bool)> {
    script
        .log()
        .into_iter()
        .filter_map(|l| match l {
            Log::RepairVideo { room, on } => Some((room, on)),
            _ => None,
        })
        .collect()
}

/// The server's switch reaches the room that is live and each later one, and
/// another rule beside it does not send it again.
#[tokio::test(start_paused = true)]
async fn every_room_repairs_video_while_the_server_wants_it() {
    let mut h = Harness::new();
    let a = owner(1);
    let rules = |cap, repair| VoiceDirective::SetVideoRules {
        owner: a,
        rules: VideoRules { cap, repair },
    };
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    assert_eq!(repairs(&h.script), [], "a server that says nothing");
    h.submit(rules(0, true));
    h.submit(rules(2_000_000, true));
    h.settle().await;
    assert_eq!(repairs(&h.script), [(1, true)]);
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    tokio::time::sleep(rejoin_delay(1)).await;
    h.settle().await;
    assert_eq!(repairs(&h.script), [(1, true), (2, true)]);
    h.submit(rules(2_000_000, false));
    h.settle().await;
    assert_eq!(repairs(&h.script)[2..], [(2, false)]);
}

/// Switched while the room is away: the next one starts as the server says
/// now.
#[tokio::test(start_paused = true)]
async fn a_switch_during_a_rejoin_reaches_the_new_room() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.outputs(a).await;
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    h.submit(VoiceDirective::SetVideoRules {
        owner: a,
        rules: VideoRules {
            cap: 0,
            repair: true,
        },
    });
    h.settle().await;
    assert_eq!(repairs(&h.script), []);
    tokio::time::sleep(rejoin_delay(1)).await;
    h.settle().await;
    assert_eq!(repairs(&h.script), [(2, true)]);
}
