//! The rows of the sidebar with the keyboard (D-496).

use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

use super::*;

pub(super) fn press(vcx: &mut VisualTestContext, keys: &'static str) {
    for key in keys.split(' ') {
        vcx.simulate_keystrokes(key);
        // A click by key comes when the key goes up.
        let keystroke = gpui::Keystroke::parse(key).unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
    }
}

fn on_row(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).rows_with_keyboard(w)) == Some("channels")
}

/// Presses Tab until the keyboard is on `rows`.
pub(super) fn tab_to(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, rows: &str) {
    let found = (0..40).any(|_| {
        press(vcx, "tab");
        vcx.update(|w, cx| shell.read(cx).rows_with_keyboard(w)) == Some(rows)
    });
    assert!(found, "Tab reaches the {rows}");
}

fn tab_to_rows(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) {
    tab_to(shell, vcx, "channels");
}

fn opened(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> i64 {
    open_channel(shell, vcx).unwrap().get()
}

/// Tab stops once, at the open channel; Up and Down go on from there and
/// stop at the ends, and Tab back returns to the row the keyboard left.
#[gpui::test]
fn the_channel_list_is_one_stop_for_tab(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    tab_to_rows(&shell, &mut vcx);
    press(&mut vcx, "down down tab");
    assert!(
        !on_row(&shell, &mut vcx),
        "on the first button of the header"
    );
    press(&mut vcx, "shift-tab");
    assert!(on_row(&shell, &mut vcx));
    // From the message box, Shift+Tab picks a message first (UI-143).
    click(&mut vcx, "composer");
    press(&mut vcx, "shift-tab");
    assert!(vcx.read_entity(&shell, |s, _| s.picked_message().is_some()));
    press(&mut vcx, "shift-tab");
    assert!(vcx.read_entity(&shell, |s, _| s.picked_message().is_none()));
    tab_to_rows(&shell, &mut vcx);
    press(&mut vcx, "enter");
    assert_eq!(opened(&shell, &mut vcx), 3);
    // Another channel opened with the mouse is where Tab stops next.
    click(&mut vcx, "channel-1");
    tab_to_rows(&shell, &mut vcx);
    press(&mut vcx, "down space");
    assert_eq!(opened(&shell, &mut vcx), 2);
    tab_to_rows(&shell, &mut vcx);
    // The category is the first row; Up stays on it, Enter folds it.
    press(&mut vcx, "home up enter");
    assert!(vcx.debug_bounds("channel-4").is_none(), "folded");
    press(&mut vcx, "enter");
    assert!(vcx.debug_bounds("channel-4").is_some());
}

/// The list scrolls along to the row the keyboard goes to.
#[gpui::test]
fn the_list_scrolls_to_the_row_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(300.)));
    tab_to_rows(&shell, &mut vcx);
    let below = bounds(&mut vcx, "sidebar").bottom();
    assert!(vcx.debug_bounds("channel-11").is_none(), "too far");
    press(&mut vcx, "end");
    let bottom = |vcx: &mut VisualTestContext| bounds(vcx, "channel-11").bottom();
    assert!(bottom(&mut vcx) <= below, "{:?}", bottom(&mut vcx));
    let header = bounds(&mut vcx, "server-strip").bottom();
    press(&mut vcx, "home");
    assert!(bounds(&mut vcx, "category-cat:1").top() >= header);
}

/// A row takes no text: what is typed goes to the message box.
#[gpui::test]
fn typing_on_a_row_goes_to_the_message_box(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    tab_to_rows(&shell, &mut vcx);
    vcx.simulate_input("hi there");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi there");
}

/// A row that goes away leaves the keyboard to the window, and a click with
/// the mouse does not put it on the row.
#[gpui::test]
fn a_row_that_goes_away_leaves_the_keyboard_in_the_window(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    tab_to_rows(&shell, &mut vcx);
    press(&mut vcx, "down down down");
    let left: Vec<_> = (fixtures::channels().iter())
        .filter(|c| c.id != ch(4))
        .cloned()
        .collect();
    vcx.update(|_, cx| {
        let kinds = vec![DeltaKind::ChannelTreeChanged {
            channels: left.into(),
        }];
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(50), kinds), cx);
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("channel-4").is_none());
    assert!(!on_row(&shell, &mut vcx));
    vcx.simulate_input("a");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "a");

    click(&mut vcx, "channel-2");
    assert_eq!(opened(&shell, &mut vcx), 2);
    assert!(!on_row(&shell, &mut vcx));
}

/// Shift+F10 opens the menu of the row: a channel's, and the volume of
/// somebody in voice.
#[gpui::test]
fn the_menu_of_a_row_opens_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    tab_to_rows(&shell, &mut vcx);
    // The person before the last channel.
    press(&mut vcx, "end up shift-f10");
    bounds(&mut vcx, "volume-menu");
    press(&mut vcx, "escape");
    assert!(on_row(&shell, &mut vcx), "back on the row");
}

/// The tabs of the servers are one stop too, with Left and Right.
#[gpui::test]
fn the_server_tabs_go_left_and_right(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let other = SessionId::new(100).unwrap();
    let servers = vcx.update(|_, cx| models.read(cx).servers.clone());
    servers.update(&mut vcx, |s, cx| {
        s.signed_in("club:8443", "Book club", other);
        s.activate(session());
        cx.notify();
    });
    vcx.run_until_parked();
    tab_to(&shell, &mut vcx, "servers");
    press(&mut vcx, "left right enter");
    let active = vcx.read_entity(&servers, |s, _| s.active().and_then(|e| e.session));
    assert_eq!(active, Some(other));
}
