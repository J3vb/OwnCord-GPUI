//! The mini player (UI-159): a watched screen goes on over another channel.

use super::*;

impl Call {
    /// The user watches heron's screen and opens a text channel.
    fn leave_the_view(cx: &mut TestAppContext) -> Self {
        let mut c = Self::standard(cx);
        c.click("play-screen-3");
        c.frames(2);
        assert!(!c.shown("mini-player"));
        c.go(1);
        c.frames(2);
        c
    }

    /// The main pane shows `channel`.
    pub(super) fn go(&mut self, channel: i64) {
        self.vcx.update(|_, cx| {
            let navigator = self.models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.open_channel(session(), ChannelId::new(channel).unwrap());
                cx.notify();
            });
        });
        let away = self.vcx.update(|_, cx| !self.models.read(cx).call_open(cx));
        self.vcx.update(|_, cx| {
            self.host.update(cx, |h, cx| {
                h.away = away;
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn corner(&mut self) -> Point<Pixels> {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds("mini-player").unwrap().origin
    }
}

#[gpui::test]
fn a_watched_screen_goes_on_over_another_channel_until_the_user_returns(cx: &mut TestAppContext) {
    let mut c = Call::leave_the_view(cx);
    assert!(c.shown("mini-player"));
    assert_eq!(c.corner(), point(px(1200. - 336.), px(800. - 300.)));
    // Only this screen is received, in the size of the player.
    let wanted = c.pictures.stage().wanted(session());
    assert_eq!(
        wanted[&screen(3)].unwrap().width,
        640,
        "at 2 pixels a point"
    );
    assert!(wanted.iter().all(|(s, w)| *s == screen(3) || w.is_none()));
    assert!(c.delivered(3) >= 2);

    // A click on it leads back, with the screen on the stage.
    c.click("mini-player");
    assert!(c.vcx.update(|_, cx| c.models.read(cx).call_open(cx)));
    assert!(!c.shown("mini-player"));
    assert_eq!(c.grid(CallGrid::stage), Some(screen(3)));
    assert!(c.grid(|g| g.plays(screen(3))));

    // Its button does so too.
    c.go(1);
    let at = c.center("mini-player");
    c.hover(at);
    c.click("mini-return");
    assert!(!c.shown("mini-player"));
}

#[gpui::test]
fn the_player_moves_with_the_pointer_and_the_arrow_keys_and_stays_there(cx: &mut TestAppContext) {
    let mut c = Call::leave_the_view(cx);
    let (start, on) = (c.corner(), c.center("mini-player"));
    let mut w = c.vcx.clone();
    let to = |x: f32, y: f32| on + point(px(x), px(y));
    let left = Some(MouseButton::Left);
    w.simulate_mouse_down(on, MouseButton::Left, Modifiers::none());
    w.run_until_parked();
    w.simulate_mouse_move(to(-200., -100.), left, Modifiers::none());
    w.run_until_parked();
    assert_eq!(c.corner(), start - point(px(200.), px(100.)));
    // Not out of the window; and a drag is no click.
    w.simulate_mouse_move(to(900., 900.), left, Modifiers::none());
    w.run_until_parked();
    assert_eq!(c.corner(), point(px(1200. - 320.), px(800. - 180.)));
    w.simulate_mouse_up(to(900., 900.), MouseButton::Left, Modifiers::none());
    assert!(c.shown("mini-player"));

    w.simulate_keystrokes("left up up");
    assert_eq!(c.corner(), point(px(880. - 24.), px(620. - 48.)));
    let there = c.corner();
    // The next time it is where it was put.
    w.simulate_keystrokes("enter");
    assert!(!c.shown("mini-player"));
    c.go(1);
    assert_eq!(c.corner(), there);
}

#[gpui::test]
fn the_player_ends_with_watching_and_gives_way_to_a_window(cx: &mut TestAppContext) {
    let mut c = Call::leave_the_view(cx);
    let at = c.center("mini-player");
    c.hover(at);
    c.click("mini-pop-out");
    assert!(!c.shown("mini-player") && c.out().is_some());
    c.vcx.update(|_, cx| {
        let grid = c.models.read(cx).call_grid.clone();
        grid.update(cx, |g, cx| {
            g.pop_out(screen(3), false);
            cx.notify();
        });
    });
    assert!(c.shown("mini-player"));
    c.asked();
    let at = c.center("mini-player");
    c.hover(at);
    c.click("mini-stop");
    assert!(!c.shown("mini-player"));
    assert_eq!(c.asked(), [Asked::Watching(vec![])]);
    // Cameras alone do not follow the user.
    assert!(c.grid(|g| g.plays(camera(2))));
}

#[gpui::test]
fn the_chat_of_the_call_has_no_player_over_it(cx: &mut TestAppContext) {
    let mut c = Call::leave_the_view(cx);
    assert!(c.shown("mini-player"));
    c.click("mini-player");
    let models = c.models.clone();
    c.vcx
        .update(|_, cx| models.update(cx, |m, cx| m.close_call(cx)));
    c.vcx.run_until_parked();
    assert!(!c.vcx.update(|_, cx| c.models.read(cx).call_open(cx)));
    assert!(!c.shown("mini-player"));
}

/// Edge case: the panel of a DM's call has the tiles, and then the window is
/// too small for them.
#[gpui::test]
fn a_dm_panel_without_room_leaves_the_stream_to_the_player(cx: &mut TestAppContext) {
    let mut c = Call::leave_the_view(cx);
    assert!(c.shown("mini-player"));
    let models = c.models.clone();
    c.vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(fixtures::LOUNGE, "heron", 3, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_dm_popup(ChannelId::new(fixtures::LOUNGE).unwrap());
            cx.notify();
        });
    });
    assert!(!c.shown("mini-player"), "the popup has it");
    c.vcx.simulate_resize(size(px(700.), px(800.)));
    assert!(c.shown("mini-player"), "too narrow for a popup");
    c.vcx.simulate_resize(size(px(1200.), px(800.)));
    assert!(!c.shown("mini-player"));
    c.go(fixtures::LOUNGE);
    assert!(!c.shown("mini-player"), "above the messages");
    c.vcx.simulate_resize(size(px(1200.), px(420.)));
    assert!(c.shown("mini-player"), "too low for the tiles");
}
