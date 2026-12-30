//! Another screen or window is picked while one is shared.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{ScreenShare, ScreenSource, ShareQuality};

use super::share_screen::{FIRST, SHARE, asked, desktop, on_air, sent, share, told};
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
    went_back(picked, SHARE.source)
}

fn went_back(picked: ScreenSource, kept: ScreenSource) -> String {
    format!("error:ScreenShareKept {{ picked: {picked:?}, kept: {kept:?}, declined: false }}")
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
    tokio::time::sleep(Duration::from_secs(7)).await;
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

/// What the desktop's dialog picked is on the air, and the user is asked for
/// something else.
async fn asked_again() -> (Harness, VoiceOwner) {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    h.settle().await;
    h.screens.tell(Event::Picked { window: true });
    h.screens.picture(1920, 1080);
    h.settle().await;
    share(&h, a, Some(desktop(2)));
    h.settle().await;
    told(&mut h, a).await;
    sent(&h.script, 1);
    (h, a)
}

/// The number of pictures sent when the first capture gives one.
async fn sent_of_the_first(h: &Harness) -> usize {
    sent(&h.script, 1);
    h.screens.picture_of(0, 1920, 1080);
    h.settle().await;
    sent(&h.script, 1)
}

/// The answer decides: before it the others see the first one, and after it
/// they do not, unless the picked one does not work.
#[tokio::test(start_paused = true)]
async fn a_pick_in_the_desktops_dialog_hides_the_share_before() {
    let (mut h, a) = asked_again().await;
    let before = asked(&h.script);
    tokio::time::sleep(Duration::from_secs(60)).await;
    assert_eq!(sent_of_the_first(&h).await, 1, "the user thinks");

    h.screens.tell(Event::Picked { window: true });
    h.settle().await;
    assert_eq!(sent(&h.script, 1), 1, "a black picture");
    assert_eq!(sent_of_the_first(&h).await, 0);
    h.screens.tell(Event::Ended(ScreenProblem::Failed));
    let back = went_back(desktop(2).source, desktop(1).source);
    assert_eq!(told(&mut h, a).await, [back]);
    assert_eq!(sent_of_the_first(&h).await, 1);
    assert_eq!(asked(&h.script), before, "the same publication");

    // A closed dialog is no failure.
    share(&h, a, Some(desktop(3)));
    h.settle().await;
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    assert_eq!(told(&mut h, a).await, [""; 0]);
    assert_eq!(sent_of_the_first(&h).await, 1);
    h.engine.close().await;
}

/// The dialog of Windows opens over a share from the client's own list. A no
/// leaves that one as it is, under its own name.
#[tokio::test(start_paused = true)]
async fn a_no_in_the_dialog_keeps_the_share_from_the_list() {
    let (mut h, a) = on_air().await;
    share(&h, a, Some(desktop(1)));
    h.settle().await;
    assert_eq!(told(&mut h, a).await, [""; 0]);
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    let back = went_back(desktop(1).source, SHARE.source);
    let back = back.replace("declined: false", "declined: true");
    assert_eq!(told(&mut h, a).await, [back]);
    assert_eq!(h.screens.captures()[0], (FIRST, Some(1080)));
    assert_eq!(sent_of_the_first(&h).await, 1);
    h.engine.close().await;
}

/// Edge case: the window picked there is minimised.
#[tokio::test(start_paused = true)]
async fn a_minimised_pick_in_the_desktops_dialog_says_so() {
    let (mut h, a) = asked_again().await;
    h.screens.tell(Event::Picked { window: true });
    h.settle().await;
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert_eq!(told(&mut h, a).await, ["ScreenShare(NoPicture)"]);
    assert_eq!(h.screens.captures()[0].1, None, "nobody expects it back");
    h.screens.picture(800, 600);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    h.engine.close().await;
}
