//! The mouse pointer in a screen that is shared already.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use owncord_voice_api::ScreenShare;

use super::share_screen::{SHARE, desktop, share, told};
use super::*;
use crate::screen::{Event, ScreenProblem};

/// The capture goes on, so nobody sees black, and a desktop that asked what
/// to share asks no second time.
#[tokio::test(start_paused = true)]
async fn the_pointer_changes_in_the_running_capture() {
    for what in [SHARE, desktop(1)] {
        let mut h = Harness::new();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        share(&h, a, Some(what));
        h.settle().await;
        h.screens.picture(1920, 1080);
        h.settle().await;
        told(&mut h, a).await;
        assert_eq!(h.screens.pointers(), [true]);
        for cursor in [false, true] {
            share(&h, a, Some(ScreenShare { cursor, ..what }));
            assert_eq!(told(&mut h, a).await, [""; 0]);
            assert_eq!(h.screens.pointers(), [cursor]);
            assert_eq!(h.screens.captures().len(), 1);
        }
        h.engine.close().await;
    }
}

/// Edge case: the pointer changes while the desktop asks for another source,
/// and the answer is no.
#[tokio::test(start_paused = true)]
async fn the_pointer_changes_while_the_desktop_asks_for_another_source() {
    let h = Harness::new();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    share(&h, a, Some(desktop(1)));
    h.settle().await;
    h.screens.picture(1920, 1080);
    h.settle().await;
    share(&h, a, Some(desktop(2)));
    h.settle().await;
    let hidden = ScreenShare {
        cursor: false,
        ..desktop(2)
    };
    share(&h, a, Some(hidden));
    h.settle().await;
    assert_eq!(h.screens.captures().len(), 2);
    h.screens.tell(Event::Ended(ScreenProblem::Declined));
    h.settle().await;
    share(&h, a, Some(hidden));
    h.settle().await;
    assert_eq!(h.screens.captures().len(), 2, "no other question");
    assert_eq!(h.screens.pointers(), [false]);
    h.engine.close().await;
}
