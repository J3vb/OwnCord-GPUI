//! Windows of their own: one video, or the whole call.

use owncord_client::CallStatus;
use owncord_ui::{Key, Text, Toast, ToastKind, toast};

use super::*;

impl Call {
    /// The window that is not the main one.
    pub(super) fn out(&mut self) -> Option<VisualTestContext> {
        self.vcx.run_until_parked();
        let main = self.vcx.update(|w, _| w.window_handle().window_id());
        let mut others: Vec<_> = (self.vcx.windows().into_iter())
            .filter(|w| w.window_id() != main)
            .collect();
        assert!(others.len() <= 1, "{} windows more", others.len());
        others
            .pop()
            .map(|w| VisualTestContext::from_window(w, &self.vcx))
    }

    fn pop_out_fox(&mut self) -> VisualTestContext {
        let at = self.center("tile-camera-2");
        self.hover(at);
        self.click("tile-pop-out");
        let out = self.out().expect("a window");
        self.frames(2);
        out
    }
}

fn center(w: &mut VisualTestContext, name: &'static str) -> Point<Pixels> {
    w.run_until_parked();
    let bounds = w.debug_bounds(name);
    bounds.unwrap_or_else(|| panic!("no {name}")).center()
}

fn click(w: &mut VisualTestContext, name: &'static str) {
    let at = center(w, name);
    w.simulate_click(at, Modifiers::none());
    w.run_until_parked();
}

fn hover(w: &mut VisualTestContext, name: &'static str) {
    let at = center(w, name);
    w.simulate_mouse_move(at, None, Modifiers::none());
    w.run_until_parked();
}

#[gpui::test]
fn a_video_moves_to_a_window_of_its_own_and_back(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let mut out = c.pop_out_fox();
    assert!(c.grid(|g| g.popped(camera(2))));
    assert!(c.shown("tile-popped"));
    assert_eq!(out.window_title().as_deref(), Some("fox — OwnCord"));
    // One stream, in the size of the window.
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted[&camera(2)].unwrap().width >= 700);

    // Only the picture, until the pointer moves on it.
    assert!(out.debug_bounds("pop-out-header").is_none());
    hover(&mut out, "pop-out");
    assert!(out.debug_bounds("pop-out-header").is_some());
    c.pass(CONTROLS_IDLE + Duration::from_millis(50));
    assert!(out.debug_bounds("pop-out-header").is_none());

    c.click("tile-bring-back");
    assert!(c.out().is_none());
    assert!(!c.shown("tile-popped"));
    c.frames(2);
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted[&camera(2)].is_some(), "the tile plays again");

    // Closing the window brings it back too.
    let mut out = c.pop_out_fox();
    hover(&mut out, "pop-out");
    click(&mut out, "pop-out-close");
    assert!(c.out().is_none());
    assert!(!c.grid(|g| g.popped(camera(2))));
}

/// A click on somebody whose video plays in a window of its own brings that
/// window to the front, and what is on the stage stays there.
#[gpui::test]
fn a_click_on_a_person_finds_their_window(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let mut out = c.pop_out_fox();
    let front = |w: &mut VisualTestContext| w.update(|w, _| w.is_window_active());
    c.vcx.update(|w, cx| {
        w.activate_window();
        let grid = c.models.read(cx).call_grid.clone();
        grid.update(cx, |g, _| g.set_stage(Some(camera(4))));
    });
    c.vcx.run_until_parked();
    assert!(!front(&mut out));
    c.vcx.update(|_, cx| {
        let fox = UserId::new(2).unwrap();
        c.models.update(cx, |m, cx| m.show_person(fox, cx));
    });
    c.vcx.run_until_parked();
    assert!(front(&mut out));
    assert_eq!(c.grid(|g| g.stage()), Some(camera(4)));
}

/// A second window does not hide the first, and the place of one that closed
/// is used again.
#[gpui::test]
fn each_pop_out_has_a_place_of_its_own(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let main = c.vcx.update(|w, _| w.window_handle().window_id());
    let pop = |c: &mut Call, n: i64, out: bool| {
        let grid = c.vcx.update(|_, cx| c.models.read(cx).call_grid.clone());
        c.vcx.update(|_, cx| {
            grid.update(cx, |g, cx| {
                g.pop_out(camera(n), out);
                cx.notify();
            });
        });
        c.vcx.run_until_parked();
        let windows = c.vcx.windows();
        let mut places: Vec<_> = (windows.into_iter())
            .filter(|w| w.window_id() != main)
            .map(|w| {
                let bounds = w.update(&mut c.vcx, |_, w, _| w.bounds());
                bounds.unwrap().origin
            })
            .collect();
        places.sort_by(|a, b| f32::from(a.x).total_cmp(&f32::from(b.x)));
        places
    };
    let first = pop(&mut c, 2, true)[0];
    let step = point(px(25.), px(25.));
    assert_eq!(pop(&mut c, 4, true), [first, first + step]);
    pop(&mut c, 2, false);
    assert_eq!(pop(&mut c, 2, true), [first, first + step]);
}

#[gpui::test]
fn a_pop_out_is_moved_by_its_picture_and_stays_above_when_asked(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let mut out = c.pop_out_fox();
    c.asked();
    let at = center(&mut out, "pop-out");
    let near = at + point(px(2.), px(0.));
    let far = at + point(px(9.), px(0.));
    out.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    out.simulate_mouse_move(near, Some(MouseButton::Left), Modifiers::none());
    assert_eq!(c.asked(), [], "a click may tremble");
    out.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::none());
    out.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
    assert_eq!(c.asked(), [Asked::Move], "once");
    out.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());

    hover(&mut out, "pop-out");
    // A press on a button does not move the window.
    let pin = center(&mut out, "pop-out-above");
    out.simulate_mouse_down(pin, MouseButton::Left, Modifiers::none());
    out.simulate_mouse_move(at, Some(MouseButton::Left), Modifiers::none());
    out.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(c.asked(), []);
    hover(&mut out, "pop-out");
    click(&mut out, "pop-out-above");
    click(&mut out, "pop-out-above");
    assert_eq!(c.asked(), [Asked::KeepAbove(true), Asked::KeepAbove(false)]);

    out.simulate_keystrokes("f");
    assert!(out.update(|w, _| w.is_fullscreen()));
    out.simulate_keystrokes("escape");
    assert!(!out.update(|w, _| w.is_fullscreen()));
    out.simulate_event(gpui::MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        click_count: 2,
        ..Default::default()
    });
    out.simulate_event(gpui::MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        click_count: 2,
        ..Default::default()
    });
    assert!(out.update(|w, _| w.is_fullscreen()));
}

#[gpui::test]
fn a_pop_out_closes_with_its_video_and_with_the_call(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let _out = c.pop_out_fox();
    // fox turns the camera off.
    c.vcx
        .update(|_, cx| fixtures::lounge(&c.models, session(), 5, &[4], &[3], cx));
    assert!(c.out().is_none());

    c.vcx
        .update(|_, cx| fixtures::lounge(&c.models, session(), 5, &[2, 4], &[3], cx));
    c.frames(2);
    assert!(!c.shown("tile-popped"), "it does not open by itself");
    let _out = c.pop_out_fox();
    c.vcx.update(|_, cx| {
        c.models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, std::time::Instant::now(), cx);
        });
    });
    assert!(c.out().is_none());
}

#[gpui::test]
fn the_whole_call_moves_to_a_window_of_its_own_and_back(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    assert!(!c.vcx.update(|_, cx| c.models.read(cx).call_open(cx)));
    c.vcx.update(|_, cx| {
        c.host.update(cx, |h, cx| {
            h.away = true;
            cx.notify();
        });
    });
    c.frames(3);
    assert!(out.debug_bounds("tile-camera-2").is_some());
    assert!(c.pictures.stage().wanted(session())[&camera(2)].is_some());
    // Its top bar moves it; it has no title bar.
    c.asked();
    let at = center(&mut out, "call-top-bar");
    out.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let far = at + point(px(9.), px(0.));
    out.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::none());
    out.simulate_mouse_up(far, MouseButton::Left, Modifiers::none());
    assert_eq!(c.asked(), [Asked::Move]);

    // The camera's preview opens in the window where it was pressed.
    click(&mut out, "call-camera");
    assert!(out.debug_bounds("camera-preview").is_some());
    assert!(!c.shown("camera-preview"));
    c.frames(2);
    click(&mut out, "camera-confirm");
    assert_eq!(c.asked(), [Asked::Camera(true)]);

    // The main window may be closed to the tray.
    click(&mut out, "call-bring-back");
    assert_eq!(c.asked(), [Asked::MainWindow]);
    assert!(c.out().is_none());
    assert!(c.vcx.update(|_, cx| c.models.read(cx).call_open(cx)));

    // Closing it brings the call back as well, and leaves that window alone.
    c.vcx.update(|_, cx| {
        c.host.update(cx, |h, cx| {
            h.away = false;
            cx.notify();
        });
    });
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    c.asked();
    click(&mut out, "call-window-close");
    assert_eq!(c.asked(), []);
    assert!(c.out().is_none());
    assert!(!c.grid(CallGrid::out));
}

/// What happens to the call is said where the call is: above its buttons, and
/// not a second time in the main window.
#[gpui::test]
fn the_calls_own_window_says_what_happens_to_the_call(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    let say = |c: &mut Call| {
        c.vcx.update(|_, cx| {
            let text = Text::new(Key::CameraRefused);
            Toast::new(ToastKind::Error, text).show_in_call(cx);
        });
        c.vcx.run_until_parked();
        let main = c.vcx.update(|_, cx| toast::shown(cx).len());
        c.vcx.update(|_, cx| toast::clear(cx));
        main
    };
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    assert_eq!(say(&mut c), 0);
    let toast = out.debug_bounds("toast").expect("a toast");
    let dock = out.debug_bounds("call-dock").unwrap();
    assert!(toast.bottom() <= dock.top(), "{toast:?} over {dock:?}");
    click(&mut out, "toast-close");
    c.pass(Duration::from_secs(1));
    assert!(out.debug_bounds("toast").is_none());

    // With the call back in the main window it is said there.
    click(&mut out, "call-bring-back");
    assert_eq!(say(&mut c), 1);
}

/// The window has the name of the voice channel. A direct call has its panel
/// instead: the window does not go along to one (D-640).
#[gpui::test]
fn the_calls_own_window_is_named_after_the_call_and_ends_with_a_direct_one(
    cx: &mut TestAppContext,
) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    assert_eq!(out.window_title().as_deref(), Some("Lounge — OwnCord"));
    let models = c.models.clone();
    c.vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(70, "ann", 2, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
        fixtures::call_in(&models, session(), 70, Duration::ZERO, cx);
    });
    c.vcx.run_until_parked();
    assert!(c.out().is_none());
}

/// The window goes by its own close button or the system's: the camera must
/// not stay on behind it.
#[gpui::test]
fn the_camera_goes_off_with_the_window_that_shows_it(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    for by_button in [true, false] {
        c.click("call-pop-out");
        let mut out = c.out().expect("the call's window");
        c.frames(2);
        click(&mut out, "call-camera");
        c.frames(2);
        assert!(c.pictures.stage().preview_wanted());
        if by_button {
            click(&mut out, "call-window-close");
        } else {
            out.update(|w, _| w.remove_window());
        }
        c.frames(2);
        assert!(c.out().is_none());
        assert!(!c.pictures.stage().preview_wanted());
        assert!(!c.shown("camera-preview"));
    }
    assert_eq!(c.asked(), []);
}

#[gpui::test]
fn the_camera_shortcut_shows_the_preview_first(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.vcx.simulate_keystrokes("ctrl-shift-v");
    assert!(c.shown("camera-preview"));
    assert_eq!(c.asked(), []);
    c.vcx.simulate_keystrokes("ctrl-shift-v");
    assert!(!c.shown("camera-preview"));
}

/// Outside a call the camera keys paste plain text.
#[gpui::test]
fn the_camera_shortcut_pastes_outside_a_call(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    let pasted = Rc::new(std::cell::Cell::new(0));
    let count = Rc::clone(&pasted);
    c.vcx.update(|w, cx| {
        w.activate_window();
        cx.on_action(move |_: &owncord_ui::kit::Paste, _| count.set(count.get() + 1));
        c.models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, std::time::Instant::now(), cx);
        });
    });
    c.vcx.run_until_parked();
    c.vcx.simulate_keystrokes("ctrl-shift-v");
    assert_eq!(pasted.get(), 1);
}

/// Its keys work before anything in the call's window was clicked.
#[gpui::test]
fn f_works_in_the_calls_own_window_at_once(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.click("tile-camera-2");
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    out.run_until_parked();
    out.simulate_keystrokes("f");
    assert!(out.update(|w, _| w.is_fullscreen()));
}

#[gpui::test]
fn a_voice_shortcut_works_in_the_calls_own_window(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.click("call-pop-out");
    let mut out = c.out().expect("the call's window");
    c.frames(2);
    out.simulate_keystrokes("ctrl-m");
    assert_eq!(c.asked(), [Asked::Key]);
}

#[gpui::test]
fn the_screen_share_key_opens_the_picker_in_a_videos_window(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.share_key_alt_l();
    let mut out = c.pop_out_fox();
    out.update(|w, _| w.activate_window());
    out.run_until_parked();
    out.simulate_keystrokes("alt-l");
    out.run_until_parked();
    assert!(out.debug_bounds("share-picker").is_some());
    assert!(!c.shown("share-picker"));
}
