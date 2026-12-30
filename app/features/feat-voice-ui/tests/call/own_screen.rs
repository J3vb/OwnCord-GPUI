//! The user's own shared screen in the call's window.

use owncord_client::types::{Picture, ScreenShareState, SoundShareState, StreamInfo, StreamLimit};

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

/// UI-240: a card over the picture says what goes out and why it is not more.
#[gpui::test]
fn a_card_over_it_says_what_goes_out(cx: &mut TestAppContext) {
    let mut c = Call::shares_the_screen(cx);
    assert!(c.shown("own-share-title") && !c.shown("own-share-line"));
    let tell = |c: &mut Call, limit| {
        let info = StreamInfo {
            size: Some(HD),
            fps: Some(24),
            bps: Some(2_000_000),
            limit,
            ..StreamInfo::default()
        };
        c.pictures.stage().tell_info(session(), screen(1), info);
        c.vcx.run_until_parked();
    };
    tell(&mut c, Some(StreamLimit::Upload));
    assert!(c.shown("own-share-line"));

    // A window that shows nothing says that in its place.
    c.sharing(ScreenShareState::NoPicture, SoundShareState::Off);
    assert!(!c.shown("own-share"));
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    assert!(c.shown("own-share"));

    c.click("own-share-stop");
    assert_eq!(c.asked().last(), Some(&Asked::Share(None, false)));
}

/// Edge case: hidden, the picture is not read any more, the share goes on,
/// and the next one shows again.
#[gpui::test]
fn the_preview_hides_and_the_share_goes_on(cx: &mut TestAppContext) {
    let mut c = Call::shares_the_screen(cx);
    let wanted = |c: &Call| c.pictures.stage().infos_wanted(session()).len();
    assert_eq!(wanted(&c), 1);
    c.asked();
    c.click("own-share-hide");
    assert!(!c.shown("own-share") && c.shown("tile-screen-1"));
    assert_eq!(wanted(&c), 0);
    assert_eq!(c.asked(), []);
    c.click("play-screen-1");
    c.pictures.add(session(), screen(1), HD, 80);
    c.frames(3);
    assert!(c.shown("own-share"));
}
