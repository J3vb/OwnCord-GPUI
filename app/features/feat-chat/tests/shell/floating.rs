//! Menus and popups close when something else opens over or beside them.

use super::under_settings::{beside_a_control, open_settings};
use super::*;

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

fn keys(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    vcx.run_until_parked();
}

type Opener = fn(&mut VisualTestContext);

/// The settings open with a key or from the tray: the status menu, a row's
/// menu and the emoji picker do not stay on top of them, and the settings
/// keep the keyboard.
#[gpui::test]
fn nothing_floats_over_the_settings(cx: &mut TestAppContext) {
    let mut open = beside_a_control(cx);
    open.2.update(|window, _| window.activate_window());
    open.2.run_until_parked();
    let openers: [(&str, Opener); 3] = [
        ("status-menu", |vcx| click(vcx, "user-identity")),
        ("menu-key-R", |vcx| right_click(vcx, "message-row-9")),
        ("emoji-0", |vcx| keys(vcx, "ctrl-e")),
    ];
    for (what, float) in openers {
        float(&mut open.2);
        assert!(shown(&mut open.2, what), "{what} opens");
        open_settings(&mut open);
        let (view, models, vcx) = &mut open;
        assert!(!shown(vcx, what), "{what} closed");
        let kept = vcx.update(|window, cx| view.read(cx).control.is_focused(window));
        assert!(kept, "{what}: the settings have the keyboard");
        vcx.update(|window, cx| {
            models.read(cx).navigator.clone().update(cx, |n, cx| {
                n.close_settings();
                cx.notify();
            });
            let composer = view.read(cx).shell.read(cx).composer().clone();
            composer.focus(window, cx);
        });
        vcx.run_until_parked();
    }
}

/// A shortcut closes what floats, and does its own work.
#[gpui::test]
fn a_shortcut_closes_what_floats(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "message-row-9");
    assert!(shown(&mut vcx, "menu-key-R"));
    keys(&mut vcx, "ctrl-k");
    assert!(!shown(&mut vcx, "menu-key-R"));
    vcx.simulate_input("ran");
    assert_eq!(composer_text(&shell, &mut vcx), "", "typed in the search");
    keys(&mut vcx, "escape");

    keys(&mut vcx, "ctrl-e");
    assert!(shown(&mut vcx, "emoji-0"));
    let before = open_channel(&shell, &mut vcx);
    keys(&mut vcx, "alt-down");
    assert!(!shown(&mut vcx, "emoji-0"));
    assert_ne!(open_channel(&shell, &mut vcx), before);
}

/// Edge case: the window loses the keyboard to another program. The menu is
/// still there when the user comes back.
#[gpui::test]
fn another_program_closes_nothing(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    keys(&mut vcx, "ctrl-e");
    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "emoji-0"));
}
