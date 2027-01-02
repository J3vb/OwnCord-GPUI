//! Watching a shared screen (UI-158): what is over the picture, its volume,
//! and zooming into it.

use gpui::{InputEvent as _, ScrollDelta, ScrollEvent, TouchEvent, TouchId, TouchPhase};
use owncord_client::types::{SharedSound, VoiceWatching};

use super::*;

const TILE: &str = "tile-screen-3";

fn stream(n: i64) -> SoundSource {
    SoundSource {
        user: user(n),
        sound: SharedSound::Stream,
    }
}

fn ctrl_wheel(w: &mut VisualTestContext, at: Point<Pixels>, notches: f32) {
    w.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 3. * notches)),
        modifiers: Modifiers::control(),
        ..Default::default()
    });
    w.run_until_parked();
}

fn drag(w: &mut VisualTestContext, from: Point<Pixels>, by: (f32, f32)) {
    let to = from + point(px(by.0), px(by.1));
    w.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    w.run_until_parked();
    w.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
    w.run_until_parked();
    w.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    w.run_until_parked();
}

impl Call {
    /// The user watches heron's screen, not on the stage.
    fn watch(cx: &mut TestAppContext) -> Self {
        let mut c = Self::standard(cx);
        c.click("play-screen-3");
        c.frames(3);
        c.asked();
        c
    }

    /// The width heron's screen is received in.
    fn wanted_width(&mut self) -> u32 {
        self.vcx.run_until_parked();
        self.pictures.stage().wanted(session())[&screen(3)]
            .unwrap()
            .width
    }
}

#[gpui::test]
fn what_arrives_and_who_watches_shows_with_the_buttons(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    c.click(TILE);
    for _ in 0..30 {
        c.frames(1);
        c.pass(Duration::from_millis(100));
    }
    assert!(!c.shown("tile-quality") && !c.shown("tile-viewers"));
    let at = c.center(TILE);
    c.hover(at);
    assert!(c.shown("tile-quality") && c.shown("tile-viewers"));
    assert!(c.shown("stream-volume"));
    // One more watches: the chip is as wide as its number, so it stays.
    c.vcx.update(|_, cx| {
        let others = [VoiceWatching {
            user_id: user(4),
            user_ids: vec![user(3)],
            music_id: None,
        }];
        fixtures::music(&c.models, Default::default(), &[], &others, cx);
    });
    assert!(c.shown("tile-viewers"));
    c.pass(CONTROLS_IDLE + Duration::from_millis(50));
    assert!(!c.shown("tile-quality") && !c.shown("stream-volume"));

    // A camera has none of it.
    let at = c.center("tile-camera-2");
    c.hover(at);
    assert!(c.shown("tile-buttons") && !c.shown("tile-quality"));
    assert!(!c.shown("tile-viewers") && !c.shown("stream-volume"));
}

#[gpui::test]
fn the_volume_moves_and_the_tile_stays(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    let at = c.center(TILE);
    c.hover(at);
    c.click("stream-volume");
    let now = c.music.volume_of(stream(3));
    assert!((20..80).contains(&now), "{now}");
    assert_eq!(c.grid(CallGrid::stage), None, "no click on the tile");

    // The slider goes on while the pointer is outside the tile, and longer
    // than the buttons stay.
    let on = c.center("stream-volume");
    let mut w = c.vcx.clone();
    w.simulate_mouse_down(on, MouseButton::Left, Modifiers::none());
    w.simulate_mouse_move(
        on - point(px(10.), px(0.)),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    let away = point(px(5.), on.y);
    w.simulate_mouse_move(away, Some(MouseButton::Left), Modifiers::none());
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("stream-volume"));
    w.simulate_mouse_move(away, Some(MouseButton::Left), Modifiers::none());
    assert_eq!(c.music.volume_of(stream(3)), 0);
    w.simulate_mouse_up(away, MouseButton::Left, Modifiers::none());
    c.pass(CONTROLS_IDLE * 2);
    assert!(!c.shown("stream-volume"));
}

#[gpui::test]
fn a_screen_is_zoomed_and_moved_and_shown_whole_again(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    c.click(TILE);
    assert_eq!(c.grid(CallGrid::stage), Some(screen(3)));
    c.with_stage(None);
    c.frames(2);
    let (at, whole) = (c.center(TILE), c.wanted_width());
    let mut w = c.vcx.clone();
    // Without Ctrl the wheel does nothing.
    w.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Lines(point(0., 9.)),
        ..Default::default()
    });
    assert_eq!(c.wanted_width(), whole);
    assert!(!c.shown("zoom-map"));

    ctrl_wheel(&mut w, at, 6.);
    let near = c.wanted_width();
    assert!(near > whole * 2 && near < whole * 5 / 2, "{whole} {near}");
    assert!(c.shown("zoom-map"));

    // A drag moves the picture and is no click; a press that stays is.
    c.frames(2);
    drag(&mut w, at, (60., 20.));
    assert_eq!(c.grid(CallGrid::stage), None);
    c.click("zoom-map");
    assert_eq!(c.grid(CallGrid::stage), None);
    w.simulate_keystrokes("left shift-down escape");
    assert_eq!(c.wanted_width(), near);

    c.click("zoom-reset");
    assert_eq!(c.wanted_width(), whole);
    assert!(!c.shown("zoom-map"));
    assert_eq!(c.grid(CallGrid::stage), None);

    ctrl_wheel(&mut w, at, 60.);
    assert_eq!(c.wanted_width(), whole * 8);
    ctrl_wheel(&mut w, at, -60.);
    assert_eq!(c.wanted_width(), whole);
    w.simulate_click(at, Modifiers::none());
    c.vcx.run_until_parked();
    assert_eq!(c.grid(CallGrid::stage), Some(screen(3)));
}

/// "Reset" goes with its own press; the keyboard stays with the picture over
/// the whole screen.
#[gpui::test]
fn the_zoom_is_reset_with_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    c.click(TILE);
    c.type_keys("f");
    c.frames(2);
    let (at, whole) = (c.center("call-full-screen"), c.wanted_width());
    let mut w = c.vcx.clone();
    ctrl_wheel(&mut w, at, 6.);
    assert!(c.shown("zoom-map"));
    for _ in 0..12 {
        c.type_keys("tab enter");
        if !c.shown("zoom-map") {
            break;
        }
    }
    assert!(!c.shown("zoom-map") && c.shown("call-full-screen"));
    assert_eq!(c.wanted_width(), whole);
    c.type_keys("tab");
    assert!(c.shown("call-full-screen") && c.shown("tile-buttons"));
}

/// What arrives and who watches is said in the video's own window too.
#[gpui::test]
fn a_pop_out_says_what_arrives_and_who_watches(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    let at = c.center(TILE);
    c.hover(at);
    c.click("tile-pop-out");
    let mut out = c.out().expect("a window");
    for _ in 0..30 {
        c.frames(1);
        c.pass(Duration::from_millis(100));
    }
    let chips = ["tile-quality", "tile-viewers"];
    let shown = |w: &mut VisualTestContext| chips.map(|name| w.debug_bounds(name).is_some());
    assert_eq!(shown(&mut out), [false, false]);
    let at = out.debug_bounds("pop-out").unwrap().center();
    out.simulate_mouse_move(at, None, Modifiers::none());
    out.run_until_parked();
    assert_eq!(shown(&mut out), [true, true]);
}

/// The zoom ends with the pictures: the next share is shown whole.
#[gpui::test]
fn a_share_that_stops_is_whole_when_it_is_back(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    let (at, whole) = (c.center(TILE), c.wanted_width());
    let mut w = c.vcx.clone();
    ctrl_wheel(&mut w, at, 3.);
    c.frames(2);
    c.click("zoom-map");
    c.pictures.end();
    c.frames(1);
    assert!(!c.shown("zoom-map"));
    c.pictures.add(session(), screen(3), HD, 80);
    c.frames(3);
    assert_eq!(c.wanted_width(), whole);
    // The keys are the call's again.
    c.hover(at);
    w.simulate_keystrokes("f");
    assert!(c.shown("call-full-screen"));
}

#[gpui::test]
fn a_pop_out_zooms_too_and_moves_its_window_only_when_whole(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    let at = c.center(TILE);
    c.hover(at);
    c.click("tile-pop-out");
    let mut out = c.out().expect("a window");
    c.frames(3);
    c.asked();
    let at = out.debug_bounds("pop-out").unwrap().center();
    out.simulate_mouse_move(at, None, Modifiers::none());
    out.run_until_parked();
    let slider = out.debug_bounds("stream-volume").unwrap().center();
    out.simulate_click(slider, Modifiers::none());
    assert!((20..80).contains(&c.music.volume_of(stream(3))));

    ctrl_wheel(&mut out, at, 6.);
    assert!(out.debug_bounds("zoom-map").is_some());
    c.frames(1);
    drag(&mut out, at, (60., 20.));
    assert_eq!(c.asked(), []);
    ctrl_wheel(&mut out, at, -60.);
    drag(&mut out, at, (60., 20.));
    assert_eq!(c.asked(), [Asked::Move]);
}

/// Two fingers zoom, one moves the picture then, and a double tap shows all
/// of it again. None of it is a click on the tile.
#[gpui::test]
fn fingers_zoom_and_move_a_screen(cx: &mut TestAppContext) {
    let mut c = Call::watch(cx);
    c.click(TILE);
    c.with_stage(None);
    c.frames(2);
    let (at, whole) = (c.center(TILE), c.wanted_width());
    let mut w = c.vcx.clone();
    let mut touch = |id, phase, x: f32| {
        let event = TouchEvent {
            id: TouchId(id),
            phase,
            position: at + point(px(x), px(0.)),
            predicted_position: None,
            force: None,
        };
        w.update(|w, cx| w.dispatch_event(event.to_platform_input(), cx));
        w.run_until_parked();
    };
    touch(1, TouchPhase::Started, -40.);
    touch(2, TouchPhase::Started, 40.);
    touch(2, TouchPhase::Moved, 80.);
    touch(1, TouchPhase::Moved, -80.);
    touch(1, TouchPhase::Ended, -80.);
    touch(2, TouchPhase::Ended, 80.);
    let near = c.wanted_width();
    assert!(
        near > whole * 3 / 2 && near < whole * 5 / 2,
        "{whole} {near}"
    );
    c.frames(2);
    let map = c.center("zoom-map");
    touch(3, TouchPhase::Started, 0.);
    touch(3, TouchPhase::Moved, 30.);
    touch(3, TouchPhase::Moved, 60.);
    touch(3, TouchPhase::Ended, 60.);
    assert_eq!(c.center("zoom-map"), map);
    assert_eq!(c.wanted_width(), near);

    c.pass(Duration::from_secs(1));
    for _ in 0..2 {
        touch(4, TouchPhase::Started, 0.);
        touch(4, TouchPhase::Ended, 0.);
        assert_eq!(c.grid(CallGrid::stage), None);
    }
    assert_eq!(c.wanted_width(), whole);
    assert!(!c.shown("zoom-map"));
}
