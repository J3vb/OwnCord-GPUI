//! The user's own shared screen in the call's window.

use owncord_client::types::{Picture, ScreenShareState, SoundShareState};

use super::*;

impl Call {
    /// The user shares their screen, and sees only that.
    fn shares_the_screen(cx: &mut TestAppContext) -> Self {
        let mut c = Self::open(cx, CameraState::Off, size(px(1200.), px(800.)));
        c.vcx.update(|_, cx| {
            fixtures::lounge(&c.models, session(), 1, &[], &[1], cx);
        });
        c.click("call-screen");
        c.click("share-go");
        c.sharing(ScreenShareState::On, SoundShareState::Off);
        c.pictures.end();
        c.pictures.add(session(), screen(1), HD, 80);
        c.frames(3);
        assert!(c.shown("tile-screen-1"));
        // The place of the window is known.
        c.pass(Duration::from_secs(3));
        c.frames(3);
        c
    }
}

/// Each picture that is drawn changes the shared screen when the window is on
/// it, which gives the next one.
#[gpui::test]
fn it_does_not_feed_itself_at_the_full_rate(cx: &mut TestAppContext) {
    let mut c = Call::shares_the_screen(cx);
    let (two_seconds, ten_seconds) = (125, 625);
    let elsewhere = c.delivered(two_seconds);
    assert!(elsewhere > 100, "{elsewhere}");

    c.on_shared.set(true);
    c.pass(Duration::from_secs(3));
    c.frames(3);
    let on_itself = c.delivered(ten_seconds);
    assert!((40..=52).contains(&on_itself), "{on_itself}");

    c.on_shared.set(false);
    c.pass(Duration::from_secs(3));
    c.frames(3);
    let elsewhere = c.delivered(two_seconds);
    assert!(elsewhere > 100, "{elsewhere}");
}

#[gpui::test]
fn an_equal_picture_is_not_drawn_again(cx: &mut TestAppContext) {
    let mut c = Call::shares_the_screen(cx);
    let feed = c.pictures.stage().feed(session(), screen(1));
    let draws = |c: &mut Call| c.host.read_with(&c.vcx, |h, _| h.draws);
    for (number, light, new) in [(1000, 1, 1), (1001, 1, 0), (1002, 1, 0), (1003, 2, 1)] {
        feed.arrived(owncord_client::types::Arrived { number, size: HD });
        let ready = feed.ready(number);
        assert_eq!(ready.len(), 1);
        for draw in ready {
            let bgra = vec![light; 64 * 36 * 4];
            let size = PictureSize {
                width: 64,
                height: 36,
            };
            feed.deliver(draw, number, Picture { size, bgra });
        }
        let before = draws(&mut c);
        c.pass(FRAME);
        assert_eq!(draws(&mut c) - before, new, "picture {number}");
    }
}
