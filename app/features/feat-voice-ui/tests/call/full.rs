//! The call's buttons over a tile that has the whole screen (UI-181).

use owncord_client::types::{ScreenShareState, SoundShareState};

use super::*;

impl Call {
    /// The camera of 4 over the whole screen, the pointer on it.
    fn full(cx: &mut TestAppContext, own: CameraState, window: Size<Pixels>) -> Self {
        let mut c = Self::open(cx, own, window);
        c.fill();
        c
    }

    fn fill(&mut self) {
        self.click("tile-camera-4");
        self.type_keys("f");
        self.point_at_it();
    }

    fn point_at_it(&mut self) {
        let at = self.center("call-full-screen");
        self.hover(at + point(px(5.), px(0.)));
        self.hover(at);
        assert!(self.shown("full-bar"));
    }
}

const LARGE: Size<Pixels> = size(px(1200.), px(800.));

/// The buttons show with the pointer and do what those of the call do; none
/// of them ends the full screen.
#[gpui::test]
fn the_calls_buttons_are_over_the_whole_screen(cx: &mut TestAppContext) {
    let mut c = Call::full(cx, CameraState::On, LARGE);
    c.pass(CONTROLS_IDLE + Duration::from_millis(50));
    assert!(!c.shown("full-bar") && !c.shown("tile-full"));
    c.point_at_it();
    c.asked();
    for (button, asked) in [
        ("full-mute", Asked::Control(VoiceControl::Mute(true))),
        ("full-camera", Asked::Camera(false)),
        ("full-leave", Asked::Leave(session())),
    ] {
        c.click(button);
        assert_eq!(c.asked().last(), Some(&asked));
        assert!(c.shown("call-full-screen"));
    }
    c.click("full-deafen");
    let deafened = |c: &Asked| matches!(c, Asked::Control(VoiceControl::Deafen(true)));
    assert!(c.asked().iter().any(deafened));

    // The menu keeps them, and has the way back.
    c.click("full-more");
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("full-bar"));
    c.type_keys("escape");
    assert!(c.shown("call-full-screen"), "only the menu went");
    c.point_at_it();
    c.click("tile-full");
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));

    // Below the mute, the message and the stage.
    c.type_keys("f");
    c.point_at_it();
    c.click("full-more");
    c.type_keys("down down down down enter");
    assert!(!c.shown("call-full-screen"));
}

/// The camera's preview and the share card open over it, and it stays when
/// they close. The picker of what to share has the window for itself.
#[gpui::test]
fn the_cards_of_the_buttons_open_over_it(cx: &mut TestAppContext) {
    let mut c = Call::full(cx, CameraState::Off, LARGE);
    c.vcx.update(|w, _| w.activate_window());
    c.pictures.add_preview(HD, 10);
    c.click("full-camera");
    let (card, bar) = (c.bounds("camera-preview"), c.bounds("full-bar"));
    assert!(card.bottom() <= bar.top(), "{card:?} over {bar:?}");
    assert!((card.center().x - bar.center().x).abs() < px(1.));
    c.type_keys("escape");
    assert!(!c.shown("camera-preview"));
    assert!(c.shown("call-full-screen"));

    c.point_at_it();
    c.click("full-share");
    assert!(c.shown("share-picker") && !c.shown("call-full-screen"));
    c.type_keys("enter");
    c.sharing(ScreenShareState::On, SoundShareState::Off);
    c.fill();
    c.click("full-share");
    assert!(c.shown("share-card"));
    c.click("full-share");
    assert!(!c.shown("share-card") && c.shown("call-full-screen"));
}

/// Tab goes through the buttons, and Enter presses them.
#[gpui::test]
fn the_buttons_over_it_take_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::full(cx, CameraState::On, LARGE);
    let mut all = Vec::new();
    // The picture and its own three buttons come first.
    c.type_keys("tab tab tab tab tab");
    c.asked();
    for _ in 0..3 {
        c.type_keys("enter tab");
        all.extend(c.asked());
    }
    assert!(c.shown("call-full-screen"));
    let mute = Asked::Control(VoiceControl::Mute(true));
    assert_eq!(all.first(), Some(&mute));
    assert_eq!(all.last(), Some(&Asked::Camera(false)));
}

/// The bar is over the name and the volume where they have no room beside
/// it.
#[gpui::test]
fn the_buttons_cover_neither_the_name_nor_the_volume(cx: &mut TestAppContext) {
    for width in [1600., 880., 700., 642.] {
        let mut c = Call::open(cx, CameraState::On, size(px(width), px(600.)));
        c.click("play-screen-3");
        c.frames(3);
        c.click("tile-screen-3");
        c.type_keys("f");
        c.point_at_it();
        let (bar, volume) = (c.bounds("full-bar"), c.bounds("stream-volume"));
        assert!(!bar.intersects(&volume), "{width}: {bar:?} on {volume:?}");
        assert!(bar.left() >= px(0.) && bar.right() <= px(width));
    }
}

/// What the rest of the window shows is hidden: a ringing call's card counts
/// on it.
#[gpui::test]
fn a_tile_over_the_whole_window_covers_it(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, LARGE);
    assert!(!c.grid(|g| g.covers()));
    c.fill();
    assert!(c.grid(|g| g.covers()));
    c.click("tile-full");
    assert!(!c.grid(|g| g.covers()));

    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    c.frames(2);
    out.simulate_keystrokes("f");
    out.run_until_parked();
    assert!(!c.grid(|g| g.covers()), "it fills a window of its own");
}
