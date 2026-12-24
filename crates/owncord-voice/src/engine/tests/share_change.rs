//! Another screen or window is picked while one is shared.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{ScreenShare, ScreenSource, ShareQuality};

use super::share_screen::{FIRST, SHARE, asked, on_air, sent, share, told};
use super::*;
use crate::screen::{Event, ScreenProblem, SourceId};

const WINDOW: SourceId = SourceId::Window {
    window: 7,
    process: 9,
};

/// The window, in another quality than the first screen.
const PICKED: ScreenShare = ScreenShare {
    source: ScreenSource::Window {
        window: 7,
        process: 9,
    },
    quality: ShareQuality::Medium,
    ..SHARE
};

fn kept(picked: ScreenSource) -> String {
    let kept = SHARE.source;
    format!("error:ScreenShareKept {{ picked: {picked:?}, kept: {kept:?} }}")
}

/// A window that is gone since it was listed: at once, or found out a little
/// later. The screen before it goes on as it was.
#[tokio::test(start_paused = true)]
async fn a_change_to_something_gone_goes_back_to_the_share_before() {
    let (mut h, a) = on_air().await;
    let before = asked(&h.script);
    let gone = ScreenShare {
        source: ScreenSource::Screen { monitor: 0 },
        ..PICKED
    };
    share(&h, a, Some(gone));
    assert_eq!(told(&mut h, a).await, [kept(gone.source)]);
    assert_eq!(h.screens.captures(), [(FIRST, Some(1080))]);
    h.screens.picture(1920, 1080);
    assert!(sent(&h.script, 1) > 0);

    share(&h, a, Some(PICKED));
    h.settle().await;
    // Until it is known, nobody sees the one before.
    assert_eq!(sent(&h.script, 1), 1, "a black picture");
    h.screens.picture_of(0, 1920, 1080);
    h.settle().await;
    assert_eq!(sent(&h.script, 1), 0);
    h.screens.tell(Event::Ended(ScreenProblem::Gone));
    assert_eq!(told(&mut h, a).await, [kept(PICKED.source)]);
    assert_eq!(h.screens.captures(), [(FIRST, Some(1080)), (WINDOW, None)]);
    h.screens.picture_of(0, 1920, 1080);
    h.settle().await;
    assert_eq!(sent(&h.script, 1), 1);
    assert_eq!(asked(&h.script), before, "the same publication");

    // The share is the first one again: stopped and started as such.
    share(&h, a, Some(SHARE));
    h.settle().await;
    assert_eq!(h.screens.captures().len(), 2);
    share(&h, a, None);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Off)"]);
    assert!(h.screens.captures().iter().all(|c| c.1.is_none()));
    h.engine.close().await;
}

/// A minimised window gives nothing for a while. It is what is shared: once
/// it is closed later, the share ends, and the screen the user turned away
/// from does not come back.
#[tokio::test(start_paused = true)]
async fn the_share_before_comes_back_only_right_after_the_change() {
    let (mut h, a) = on_air().await;
    share(&h, a, Some(PICKED));
    h.settle().await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(h.screens.captures()[0].1.is_some());
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(h.screens.captures(), [(FIRST, None), (WINDOW, Some(720))]);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(NoPicture)"]);
    h.screens.tell(Event::Ended(ScreenProblem::Gone));
    let off = ["error:ScreenShare(Gone)", "ScreenShare(Off)"];
    assert_eq!(told(&mut h, a).await, off);
    h.engine.close().await;
}

/// The user goes back by themselves before the other one gave a picture.
#[tokio::test(start_paused = true)]
async fn picking_the_running_share_again_drops_the_other() {
    let (mut h, a) = on_air().await;
    share(&h, a, Some(PICKED));
    h.settle().await;
    share(&h, a, Some(SHARE));
    h.settle().await;
    assert_eq!(h.screens.captures(), [(FIRST, Some(1080)), (WINDOW, None)]);
    sent(&h.script, 1);
    h.screens.picture_of(0, 1920, 1080);
    h.settle().await;
    assert_eq!(sent(&h.script, 1), 1);
    assert_eq!(told(&mut h, a).await, [""; 0]);
    h.engine.close().await;
}
