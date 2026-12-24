//! What opens and closes again leaves no view behind (D-555).

use owncord_ui::testing::leaves_nothing_behind;

use super::*;

/// Opens and closes something in a window of its own; `shown` is on screen
/// only in between.
fn let_go(
    cx: &mut TestAppContext,
    open: impl Fn(&mut VisualTestContext),
    shown: &'static str,
    close: impl Fn(&mut VisualTestContext),
) {
    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    leaves_nothing_behind(cx, |_| {
        open(&mut vcx);
        assert!(vcx.debug_bounds(shown).is_some(), "{shown} did not open");
        close(&mut vcx);
        assert!(vcx.debug_bounds(shown).is_none(), "{shown} did not close");
    });
}

fn escape(vcx: &mut VisualTestContext) {
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
}

fn on_row(row: &'static str, button: &'static str) -> impl Fn(&mut VisualTestContext) {
    move |vcx| {
        hover(vcx, row);
        click(vcx, button);
    }
}

fn press(button: &'static str) -> impl Fn(&mut VisualTestContext) {
    move |vcx| click(vcx, button)
}

#[gpui::test]
fn the_pins(cx: &mut TestAppContext) {
    let_go(cx, press("toggle-pins"), "pins-panel", press("toggle-pins"));
}

#[gpui::test]
fn the_media_window(cx: &mut TestAppContext) {
    let_go(cx, press("toggle-media"), "media-panel", escape);
}

#[gpui::test]
fn a_thread(cx: &mut TestAppContext) {
    let_go(
        cx,
        press("thread-chip-3"),
        "thread-title",
        press("thread-close"),
    );
}

#[gpui::test]
fn another_channel(cx: &mut TestAppContext) {
    let there_and_back = |vcx: &mut VisualTestContext| {
        click(vcx, "channel-2");
        click(vcx, "channel-1");
    };
    let_go(cx, there_and_back, "message-row-11", press("channel-2"));
}

#[gpui::test]
fn the_emoji_picker(cx: &mut TestAppContext) {
    let_go(cx, press("emoji-button"), "emoji-0", escape);
}

#[gpui::test]
fn the_reaction_picker(cx: &mut TestAppContext) {
    let_go(
        cx,
        on_row("message-row-9", "hover-react-9"),
        "emoji-0",
        escape,
    );
}

#[gpui::test]
fn the_own_status(cx: &mut TestAppContext) {
    let_go(cx, press("user-identity"), "status-menu", escape);
}

#[gpui::test]
fn a_question(cx: &mut TestAppContext) {
    let open = on_row("message-row-11", "hover-delete-11");
    let_go(cx, open, "delete-message-confirm", escape);
}

#[gpui::test]
fn an_edit(cx: &mut TestAppContext) {
    let open = on_row("message-row-11", "hover-edit-11");
    let_go(cx, open, "edit-cancel", press("edit-cancel"));
}

#[gpui::test]
fn a_reply(cx: &mut TestAppContext) {
    let open = on_row("message-row-9", "hover-reply-9");
    let_go(cx, open, "reply-bar", escape);
}

/// The window itself, as when it goes to the tray and comes back.
#[gpui::test]
fn the_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    leaves_nothing_behind(cx, |cx| {
        let (shell, mut vcx) = super::reopen::reopen(cx, &models, size);
        drop(shell);
        vcx.update(|w, _| w.remove_window());
    });
}
