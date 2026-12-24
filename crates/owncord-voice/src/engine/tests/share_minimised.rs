//! Sharing a window that shows nothing, as a minimised one.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::{ScreenShare, ScreenSource};

use super::share_screen::{SHARE, desktop, share, sound, told};
use super::*;
use crate::app_sound::Told;

const fn window(window: u64) -> ScreenShare {
    ScreenShare {
        source: ScreenSource::Window { window, process: 9 },
        ..SHARE
    }
}

async fn wait(h: &Harness, millis: u64) {
    tokio::time::advance(Duration::from_millis(millis)).await;
    h.settle().await;
}

/// What the rooms were asked about shared sounds.
fn sounds(script: &Script) -> usize {
    let about = |l: &&Log| matches!(l, Log::PublishSound { .. } | Log::WithdrawSound { .. });
    script.log().iter().filter(about).count()
}

#[tokio::test(start_paused = true)]
async fn a_window_that_shows_nothing_says_so_and_is_not_heard() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(window(7)));
    sound(&h, a);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    wait(&h, 2_900).await;
    assert_eq!(told(&mut h, a).await, [""; 0]);
    wait(&h, 100).await;
    assert_eq!(told(&mut h, a).await, ["ScreenShare(NoPicture)"]);
    wait(&h, 2_000).await;
    assert_eq!(h.apps.captures().len(), 0);
    assert_eq!(sounds(&h.script), 0);
    // The user opens it.
    h.screens.picture(800, 600);
    let begins = ["ScreenShare(Starting)", "ScreenShare(On)"];
    assert_eq!(told(&mut h, a).await, begins);
    assert_eq!(h.apps.captures().len(), 1);
    h.engine.close().await;
}

/// Edge case: it takes the place of a window that was seen and heard. That
/// one is not heard any more, and the call keeps the track for the new one.
#[tokio::test(start_paused = true)]
async fn a_window_that_shows_nothing_in_place_of_another_is_not_heard_either() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(window(7)));
    sound(&h, a);
    h.settle().await;
    h.screens.picture(800, 600);
    h.settle().await;
    h.apps.tell(Told::Started);
    h.settle().await;
    told(&mut h, a).await;
    assert_eq!(sounds(&h.script), 1);

    share(&h, a, Some(window(8)));
    h.settle().await;
    let running = |h: &Harness| h.apps.captures().iter().filter(|c| c.1).count();
    assert_eq!(running(&h), 0);
    wait(&h, 3_000).await;
    assert_eq!(told(&mut h, a).await, ["ScreenShare(NoPicture)"]);
    h.screens.picture(800, 600);
    assert_eq!(told(&mut h, a).await, ["ScreenShare(On)"]);
    assert_eq!(running(&h), 1);
    assert_eq!(sounds(&h.script), 1, "still the first track");
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn the_desktops_question_may_take_its_time() {
    let mut h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    assert_eq!(told(&mut h, a).await, ["ScreenShare(Starting)"]);
    wait(&h, 60_000).await;
    assert_eq!(told(&mut h, a).await, [""; 0]);
    h.engine.close().await;
}
