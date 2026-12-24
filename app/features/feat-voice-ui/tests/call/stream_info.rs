//! How a stream goes (UI-183): the list under the size of a watched screen.

use owncord_client::types::StreamInfo;

use super::*;

const TILE: &str = "tile-screen-3";

impl Call {
    /// The user watches heron's screen, whose size and rate are known.
    fn measured(cx: &mut TestAppContext) -> Self {
        let mut c = Self::standard(cx);
        c.click("play-screen-3");
        c.arrive();
        c.asked();
        c
    }

    fn arrive(&mut self) {
        for _ in 0..30 {
            self.frames(1);
            self.pass(Duration::from_millis(100));
        }
    }

    /// Whether the engine is asked to read heron's screen.
    fn reads(&mut self) -> bool {
        self.vcx.run_until_parked();
        let wanted = self.pictures.stage().infos_wanted(session());
        assert!(wanted.len() <= 1);
        wanted.contains(&screen(3))
    }

    fn loses(&mut self, permille: u16) {
        let info = StreamInfo {
            loss_permille: Some(permille),
            ..StreamInfo::default()
        };
        self.pictures.stage().tell_info(session(), screen(3), info);
        self.vcx.run_until_parked();
    }
}

/// It is read only while the list is open, and the list stays when the
/// pointer rests or goes.
#[gpui::test]
fn a_press_on_the_size_shows_how_the_stream_goes(cx: &mut TestAppContext) {
    let mut c = Call::measured(cx);
    let at = c.center(TILE);
    c.hover(at);
    assert!(!c.shown("stream-info") && !c.reads());
    c.click("tile-quality");
    assert!(c.shown("stream-info") && c.reads());
    assert_eq!(c.grid(CallGrid::stage), None, "no press on the tile");
    c.pass(CONTROLS_IDLE * 2);
    let away = c.center("call-line");
    c.hover(away);
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("stream-info") && c.reads());

    // Lost packets are marked once they show.
    c.loses(9);
    assert!(!c.shown("stream-info-lossy"));
    c.loses(21);
    assert!(c.shown("stream-info-lossy"));

    // A press on it again closes it, and so do Escape and a press elsewhere.
    c.click("tile-quality");
    assert!(!c.shown("stream-info") && !c.reads());
    let at = c.center(TILE);
    c.hover(at);
    c.click("tile-quality");
    c.vcx.simulate_keystrokes("escape");
    assert!(!c.shown("stream-info") && !c.reads());
    c.hover(at);
    c.click("tile-quality");
    assert!(c.reads());
    c.click("call-line");
    assert!(!c.shown("stream-info") && !c.reads());
}

#[gpui::test]
fn the_list_opens_and_closes_with_the_keyboard(cx: &mut TestAppContext) {
    let mut c = Call::measured(cx);
    c.click(TILE);
    c.arrive();
    // Over the whole screen it is the first stop, and Escape closes the list
    // before it ends that.
    c.type_keys("f tab tab enter");
    assert!(c.shown("stream-info") && c.reads());
    c.type_keys("escape");
    assert!(!c.shown("stream-info") && !c.reads());
    assert!(c.shown("call-full-screen") && c.shown("tile-quality"));
    // The keyboard is back on the size.
    c.type_keys("enter");
    assert!(c.shown("stream-info"));
}

/// Edge case: the call goes from the screen with the list open.
#[gpui::test]
fn nothing_is_read_while_the_call_is_not_on_the_screen(cx: &mut TestAppContext) {
    let mut c = Call::measured(cx);
    let at = c.center(TILE);
    c.hover(at);
    c.click("tile-quality");
    assert!(c.reads());
    let general = owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap();
    c.vcx.update(|_, cx| {
        let navigator = c.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), general);
            cx.notify();
        });
    });
    assert!(!c.reads());
}

#[gpui::test]
fn a_window_of_its_own_has_the_list_too(cx: &mut TestAppContext) {
    let mut c = Call::measured(cx);
    let at = c.center(TILE);
    c.hover(at);
    c.click("tile-pop-out");
    let mut out = c.out().expect("a window");
    c.arrive();
    let middle = out.debug_bounds("pop-out").unwrap().center();
    out.simulate_mouse_move(middle, None, Modifiers::none());
    out.run_until_parked();
    let size = out.debug_bounds("tile-quality").unwrap().center();
    out.simulate_click(size, Modifiers::none());
    c.pass(CONTROLS_IDLE * 2);
    assert!(out.debug_bounds("stream-info").is_some() && c.reads());
    out.simulate_keystrokes("escape");
    c.pass(CONTROLS_IDLE * 2);
    assert!(out.debug_bounds("pop-out-header").is_none() && !c.reads());
}
