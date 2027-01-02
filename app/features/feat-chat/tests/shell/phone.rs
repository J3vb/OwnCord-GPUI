//! The chat on a phone (UI-270).

use gpui::{Edges, WindowInsets};
use owncord_ui::theme::{FINGER, Theme};

use super::fingers::{PHONE, drawn, right, settle, swipe};
use super::recording::with_mic;
use super::*;

/// The shell on a touch screen of `window`.
fn on_touch(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
) -> (
    Entity<ServerShell>,
    Rc<Sent>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, window);
    to_touch(&mut vcx);
    (shell, sent, vcx, models)
}

fn to_touch(vcx: &mut VisualTestContext) {
    vcx.update(|w, cx| {
        Theme::set_touch(true, cx);
        w.refresh();
    });
    settle(vcx);
}

/// Brings the channels in over the chat.
fn channels(vcx: &mut VisualTestContext) {
    let from = bounds(vcx, "main-title").center();
    swipe(vcx, from, right(200.));
}

/// The system keeps `top` and `bottom` for itself, and `keyboard` while the
/// user writes.
fn keep(vcx: &mut VisualTestContext, top: f32, bottom: f32, keyboard: f32) {
    let edges = |top: f32, bottom: f32| Edges {
        top: px(top),
        bottom: px(bottom),
        ..Edges::default()
    };
    let insets = WindowInsets {
        safe_area: edges(top, bottom),
        ime: edges(0., keyboard),
        ..WindowInsets::default()
    };
    let window = vcx.update(|w, _| w.window_handle());
    vcx.simulate_window_insets_change(window, insets);
    settle(vcx);
}

/// The phone's screen is for a small screen under a finger. A mouse in a
/// window of that size and a finger on a large screen keep the desktop's.
#[gpui::test]
fn only_a_small_touch_screen_is_a_phone(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, PHONE);
    assert!(!drawn(&mut vcx, "header-more"), "a mouse");
    to_touch(&mut vcx);
    assert!(drawn(&mut vcx, "header-more") && !drawn(&mut vcx, "toggle-pins"));
    vcx.simulate_resize(size(px(1180.), px(820.)));
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "header-more"), "a tablet");
    assert!(drawn(&mut vcx, "toggle-pins") && drawn(&mut vcx, "sidebar"));
}

/// What a finger presses is 44 px at least.
#[gpui::test]
fn a_finger_has_room(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = on_touch(cx, PHONE);
    for name in ["header-search", "header-more", "send-button"] {
        let b = bounds(&mut vcx, name);
        assert!(b.size.width >= FINGER && b.size.height >= FINGER, "{name}");
    }
    channels(&mut vcx);
    for name in ["sidebar-search", "channel-2", "direct-folder"] {
        assert!(bounds(&mut vcx, name).size.height >= FINGER, "{name}");
    }
}

/// The channels stand over the whole height of the screen, also where the
/// system keeps room, and a press beside them puts them away.
#[gpui::test]
fn the_channels_cover_the_height(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = on_touch(cx, PHONE);
    keep(&mut vcx, 47., 34., 0.);
    channels(&mut vcx);
    let list = bounds(&mut vcx, "sidebar-overlay");
    assert_eq!(bounds(&mut vcx, "sidebar").size.width, px(320.));
    // The app draws the chat inside what the system keeps.
    assert_eq!(list.top(), px(-47.));
    assert_eq!(list.bottom(), PHONE.height + px(34.));
    let first = bounds(&mut vcx, "sidebar-search");
    assert!(first.top() >= px(0.), "{first:?}");
    let beside = bounds(&mut vcx, "list-shade").right_center() - right(20.);
    press(&mut vcx, beside);
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// The direct messages are rows among the channels. One of them opens its
/// chat and puts the list away.
#[gpui::test]
fn a_direct_message_opens_from_the_channels(cx: &mut TestAppContext) {
    // So high that every row is drawn.
    let high = size(PHONE.width, px(1400.));
    let (shell, _, mut vcx, models) = on_touch(cx, high);
    vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(100, "ann", 2, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
    });
    channels(&mut vcx);
    click(&mut vcx, "direct-row-0");
    settle(&mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(100)));
    assert!(!drawn(&mut vcx, "sidebar-overlay"));

    // "Direct" folds them, but for the one that is open.
    channels(&mut vcx);
    assert!(drawn(&mut vcx, "direct-folder-search"));
    click(&mut vcx, "direct-folder");
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "direct-folder-search"));
    assert!(drawn(&mut vcx, "direct-row-0"));
}

/// "…" has what the header of a desktop shows as buttons.
#[gpui::test]
fn the_menu_of_the_header_opens_the_pins(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, _) = on_touch(cx, PHONE);
    *sent.pins.borrow_mut() = vec![pinned(3)];
    click(&mut vcx, "header-more");
    vcx.simulate_keystrokes("down enter");
    settle(&mut vcx);
    assert!(drawn(&mut vcx, "pin-card-0"));
    assert_eq!(sent.pin_reads.get(), 1);
}

/// The magnifying glass over the channels looks for a conversation.
#[gpui::test]
fn a_press_on_the_search_finds_a_conversation(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = on_touch(cx, PHONE);
    channels(&mut vcx);
    click(&mut vcx, "sidebar-search");
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
    vcx.simulate_input("o");
    vcx.run_until_parked();
    assert!(!vcx.read_entity(&shell, |s, cx| s.jump_results(cx).is_empty()));
}

/// A call has a row over the user bar, and a bar over a chat that is not its
/// own, which leads to it.
#[gpui::test]
fn a_call_stands_over_the_user_bar(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = on_touch(cx, PHONE);
    assert!(!drawn(&mut vcx, "voice-strip") && !drawn(&mut vcx, "call-bar"));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), Duration::from_secs(761), cx);
    });
    settle(&mut vcx);
    let (row, bar) = (
        bounds(&mut vcx, "voice-strip"),
        bounds(&mut vcx, "user-bar"),
    );
    assert!(row.bottom() <= bar.top(), "{row:?} over {bar:?}");
    assert_eq!(row.size.width, PHONE.width);
    assert!(drawn(&mut vcx, "voice-status") && drawn(&mut vcx, "call-bar-detail"));
    click(&mut vcx, "call-bar");
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "call-bar"), "this is the call's channel");
    assert!(sent.voice.borrow().is_empty(), "nobody left");
}

/// The microphone and Send share one place: the microphone is there while
/// there is nothing to send.
#[gpui::test]
fn the_first_letter_brings_the_send_button(cx: &mut TestAppContext) {
    let (mut r, _) = with_mic(cx);
    r.vcx.simulate_resize(PHONE);
    assert!(drawn(&mut r.vcx, "voice-record") && drawn(&mut r.vcx, "send-button"));
    to_touch(&mut r.vcx);
    assert!(drawn(&mut r.vcx, "voice-record") && !drawn(&mut r.vcx, "send-button"));
    click(&mut r.vcx, "composer");
    r.vcx.simulate_input("a");
    settle(&mut r.vcx);
    assert!(!drawn(&mut r.vcx, "voice-record") && drawn(&mut r.vcx, "send-button"));
    r.vcx.simulate_keystrokes("backspace");
    settle(&mut r.vcx);
    assert!(drawn(&mut r.vcx, "voice-record") && !drawn(&mut r.vcx, "send-button"));
}

/// Edge case: the keyboard comes in. The message box stands right above it
/// without the bars, and what covers the window ends there too.
#[gpui::test]
fn the_keyboard_takes_the_place_of_the_bars(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = on_touch(cx, PHONE);
    keep(&mut vcx, 47., 34., 0.);
    assert!(drawn(&mut vcx, "user-bar"));
    assert_eq!(
        vcx.update(|w, _| owncord_ui::room(w)),
        size(PHONE.width, PHONE.height - px(81.))
    );
    keep(&mut vcx, 47., 34., 336.);
    assert!(!drawn(&mut vcx, "user-bar"));
    // The app draws the chat above the keyboard.
    let below = PHONE.height - bounds(&mut vcx, "composer").bottom();
    assert!(below >= px(0.) && below < px(24.), "{below:?}");
    assert_eq!(
        vcx.update(|w, _| owncord_ui::room(w).height),
        PHONE.height - px(47. + 336.)
    );
    keep(&mut vcx, 47., 34., 0.);
    assert!(drawn(&mut vcx, "user-bar"));
}
