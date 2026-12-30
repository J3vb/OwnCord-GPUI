//! The call with the keyboard alone (D-510).

use super::*;

/// Presses each of `keys` and lets it go: a click by key comes then.
fn press(w: &mut VisualTestContext, keys: &'static str) {
    for key in keys.split(' ') {
        w.simulate_keystrokes(key);
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        w.simulate_event(gpui::KeyUpEvent { keystroke });
        w.run_until_parked();
    }
}

impl Call {
    pub(super) fn type_keys(&mut self, keys: &'static str) {
        press(&mut self.vcx, keys);
    }

    /// The tile whose buttons show.
    fn with_buttons(&mut self) -> Option<&'static str> {
        self.vcx.run_until_parked();
        let at = self.vcx.debug_bounds("tile-buttons")?;
        let tiles = [
            "tile-camera-1",
            "tile-camera-2",
            "tile-screen-3",
            "tile-camera-4",
        ];
        tiles.into_iter().find(|t| {
            let tile = self.vcx.debug_bounds(t);
            tile.is_some_and(|t| t.contains(&at.center()))
        })
    }

    /// Presses Tab until a tile has the keyboard.
    fn tab_to_tiles(&mut self) -> &'static str {
        for _ in 0..20 {
            self.type_keys("tab");
            if let Some(tile) = self.with_buttons() {
                return tile;
            }
        }
        panic!("Tab reaches no tile");
    }

    /// What Enter asks the app for on each stop of Tab after the tiles, up
    /// to `last`.
    fn asked_by_each_stop(&mut self, last: &Asked) -> Vec<Asked> {
        let mut all = Vec::new();
        self.tab_to_tiles();
        while self.with_buttons().is_some() {
            self.type_keys("tab");
        }
        for _ in 0..30 {
            self.asked();
            // The menus and pickers have tests of their own.
            self.type_keys("enter");
            all.extend(self.asked());
            if all.last() == Some(last) {
                return all;
            }
            self.type_keys("escape tab");
        }
        panic!("Tab reaches nothing that asks for {last:?}: {all:?}");
    }
}

/// The tiles are one stop for Tab. The arrows go to the tile on that side,
/// Enter puts it on the stage, and its buttons show without the pointer.
#[gpui::test]
fn the_arrows_go_from_tile_to_tile(cx: &mut TestAppContext) {
    // The screen is large, the cameras stand below it: 2, 4, 1.
    let mut c = Call::standard(cx);
    assert_eq!(c.with_buttons(), None);
    assert_eq!(c.tab_to_tiles(), "tile-camera-2");
    for (key, tile) in [
        ("right", "tile-camera-4"),
        ("up", "tile-screen-3"),
        ("down", "tile-camera-4"),
        ("right", "tile-camera-1"),
        // There is nothing further right.
        ("right", "tile-camera-1"),
        ("home", "tile-camera-2"),
        ("end", "tile-camera-1"),
        ("left", "tile-camera-4"),
    ] {
        c.type_keys(key);
        assert_eq!(c.with_buttons(), Some(tile), "{key}");
    }

    // The pointer takes over once it moves, but not from under the keyboard.
    let away = c.center("call-line");
    c.hover(away);
    assert_eq!(c.with_buttons(), None);
    c.type_keys("tab");
    assert_eq!(c.with_buttons(), Some("tile-camera-4"));
    c.hover(away + point(px(5.), px(0.)));
    assert_eq!(c.with_buttons(), Some("tile-camera-4"));

    // From its last button Tab leaves the tiles, also with one that waits.
    c.type_keys("tab tab tab tab tab tab tab tab");
    assert_eq!(c.with_buttons(), None);

    assert_eq!(c.tab_to_tiles(), "tile-camera-4");
    assert_eq!(c.grid(CallGrid::stage), None);
    c.type_keys("enter");
    let staged = c.grid(CallGrid::stage).unwrap();
    assert_eq!((staged.user, staged.kind), (user(4), VideoKind::Camera));
    assert_eq!(c.with_buttons(), Some("tile-camera-4"), "it keeps it");
}

/// A button that goes with its press leaves the keyboard on the tile.
#[gpui::test]
fn a_screen_is_watched_and_left_with_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.tab_to_tiles();
    c.type_keys("up");
    assert_eq!(c.with_buttons(), Some("tile-screen-3"));
    // Enter on the tile is "Watch".
    c.type_keys("enter");
    assert_eq!(c.asked(), [Asked::Watching(vec![user(3)])]);
    assert_eq!(c.with_buttons(), Some("tile-screen-3"));
    // "Stop watching" comes after its sizes and its pin.
    c.type_keys("tab tab tab tab tab enter");
    assert_eq!(c.asked(), [Asked::Watching(vec![])]);
    assert_eq!(c.with_buttons(), Some("tile-screen-3"));
    c.type_keys("enter");
    assert_eq!(c.asked(), [Asked::Watching(vec![user(3)])]);
}

/// Over the whole screen Tab stays on the picture and its buttons, which go
/// again when no key comes; Escape leaves the keyboard on the tile.
#[gpui::test]
fn tab_stays_in_the_picture_over_the_whole_screen(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let tile = c.tab_to_tiles();
    c.type_keys("f");
    assert!(c.shown("call-full-screen"));
    assert!(!c.shown("tile-buttons"), "only the picture");
    c.type_keys("tab");
    assert!(c.shown("tile-buttons"));
    c.pass(CONTROLS_IDLE + Duration::from_millis(50));
    assert!(!c.shown("tile-buttons"));
    // On a button they stay as long as it has the keyboard.
    c.type_keys("tab tab");
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("tile-buttons"));
    let at = c.center("call-full-screen");
    c.hover(at);
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("tile-buttons"), "the pointer takes them away");
    for _ in 0..12 {
        c.type_keys("tab");
        assert!(c.shown("call-full-screen"), "Tab went out of it");
    }
    c.type_keys("escape");
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));
    assert_eq!(c.with_buttons(), Some(tile));

    // With the mouse nothing changed: F, and Tab brings the buttons.
    c.click("tile-camera-4");
    c.type_keys("f");
    let at = c.center("call-full-screen");
    c.vcx.simulate_click(at, Modifiers::none());
    for _ in 0..8 {
        c.type_keys("tab");
        assert!(c.shown("call-full-screen") && c.shown("tile-buttons"));
    }
    c.type_keys("f");
    assert!(!c.shown("call-full-screen"));
}

/// Every button of the call's bars takes Tab and Enter, up to "Leave".
#[gpui::test]
fn the_buttons_below_the_tiles_take_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let all = c.asked_by_each_stop(&Asked::Leave(session()));
    for asked in [
        Asked::Control(VoiceControl::Mute(true)),
        Asked::Camera(false),
    ] {
        assert!(all.contains(&asked), "{asked:?} in {all:?}");
    }
}

/// A window with one video shows its buttons for Tab.
#[gpui::test]
fn a_pop_out_shows_its_buttons_for_tab(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let at = c.center("tile-camera-2");
    c.hover(at);
    c.click("tile-pop-out");
    let mut out = c.out().expect("a window");
    c.frames(2);
    assert!(out.debug_bounds("pop-out-header").is_none());
    press(&mut out, "tab");
    assert!(out.debug_bounds("pop-out-header").is_some());
    press(&mut out, "tab");
    c.pass(CONTROLS_IDLE * 2);
    assert!(out.debug_bounds("pop-out-header").is_some(), "on a button");
    // The last one closes the window.
    press(&mut out, "tab tab enter");
    assert!(c.out().is_none());
}
