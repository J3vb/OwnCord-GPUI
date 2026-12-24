//! A watched screen whose owner stops sharing: it says so for a moment, and
//! goes on when it is shared again meanwhile.

use owncord_ui::toast;
use owncord_viewmodel::ENDED_COVER;

use super::*;

const SOON: Duration = Duration::from_millis(50);

impl Call {
    /// heron shares a screen, or stops.
    fn shares(&mut self, on: bool) {
        let screens: &[i64] = if on { &[3] } else { &[] };
        self.vcx.update(|_, cx| {
            fixtures::lounge(&self.models, session(), 5, &[2, 4], screens, cx);
        });
        self.vcx.run_until_parked();
    }

    fn toasts(&mut self) -> Vec<String> {
        let shown = self.vcx.update(|_, cx| toast::shown(cx));
        shown.into_iter().map(|t| t.message).collect()
    }
}

#[gpui::test]
fn a_tile_says_that_the_stream_ended_and_goes_on_when_it_is_back(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("play-screen-3");
    c.frames(2);
    c.asked();
    c.shares(false);
    let at = c.center("tile-screen-3");
    c.hover(at);
    assert!(c.shown("stream-ended") && !c.shown("tile-buttons"));

    // Another source, or the same one with its sound.
    c.pass(ENDED_COVER - SOON);
    c.shares(true);
    c.pass(ENDED_COVER);
    assert!(!c.shown("stream-ended"));
    assert!(!c.shown("play-screen-3"), "it plays without a press");
    assert_eq!(c.asked(), []);
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted[&screen(3)].is_some());

    c.shares(false);
    c.pass(ENDED_COVER + SOON);
    assert!(!c.shown("tile-screen-3"));
    assert_eq!(c.asked(), [Asked::Watching(vec![])]);
    assert_eq!(c.toasts(), Vec::<String>::new(), "the tile said it");
}

#[gpui::test]
fn a_window_of_its_own_closes_after_a_word_of_farewell(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("play-screen-3");
    c.hover(point(px(1.), px(1.)));
    let at = c.center("tile-screen-3");
    c.hover(at);
    c.click("tile-pop-out");
    c.shares(false);
    let mut out = c.out().expect("it stays for a moment");
    assert!(out.debug_bounds("stream-ended").is_some());
    c.shares(true);
    c.pass(ENDED_COVER + SOON);
    let mut out = c.out().expect("it goes on");
    assert!(out.debug_bounds("stream-ended").is_none());

    c.shares(false);
    c.pass(ENDED_COVER + SOON);
    assert!(c.out().is_none());
    assert_eq!(c.toasts(), ["heron ended the stream"]);
}

#[gpui::test]
fn the_full_screen_and_the_mini_player_say_it_when_they_go(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("play-screen-3");
    c.click("tile-screen-3");
    c.vcx.simulate_keystrokes("f");
    assert!(c.shown("call-full-screen"));
    c.shares(false);
    assert!(c.shown("call-full-screen") && c.shown("stream-ended"));
    c.pass(ENDED_COVER + SOON);
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));
    assert_eq!(c.toasts(), ["heron ended the stream"]);
    c.vcx.update(|_, cx| toast::clear(cx));

    c.shares(true);
    c.click("play-screen-3");
    c.frames(2);
    c.go(1);
    c.frames(2);
    c.shares(false);
    assert!(c.shown("mini-player") && c.shown("stream-ended"));
    c.pass(ENDED_COVER + SOON);
    assert!(!c.shown("mini-player"));
    assert_eq!(c.toasts(), ["heron ended the stream"]);
}
