//! A message picked with the keyboard (UI-143).

use super::*;
use owncord_client::types::MessageKey;

use super::row_keys::press;

const ROWS: i64 = 12;

fn picked(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<i64> {
    vcx.read_entity(shell, |s, _| s.picked_message())
        .map(|key| match key {
            MessageKey::Server(id) => id.get(),
            MessageKey::Local(_) => 0,
        })
}

fn in_composer(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
}

/// Shift+Tab in the message box picks the newest message; the arrows, Home
/// and End go to another one and stop at the ends. Escape and Tab go back
/// to typing.
#[gpui::test]
fn the_arrows_move_the_pick_and_escape_ends_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab");
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS));
    bounds(&mut vcx, "pick-hint");
    assert!(vcx.debug_bounds("composer-keys").is_none());
    bounds(&mut vcx, "hover-bar");
    press(&mut vcx, "down up up");
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS - 2));
    press(&mut vcx, "home up");
    assert_eq!(picked(&shell, &mut vcx), Some(1));
    press(&mut vcx, "end");
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS));
    for back in ["escape", "tab"] {
        press(&mut vcx, back);
        assert_eq!(picked(&shell, &mut vcx), None);
        assert!(in_composer(&shell, &mut vcx), "{back}");
        assert!(vcx.debug_bounds("pick-hint").is_none());
        press(&mut vcx, "shift-tab");
    }
}

/// R replies and E edits, as the entries of the menu do; Enter opens the
/// menu, whose Escape comes back to the message.
#[gpui::test]
fn the_keys_act_on_the_picked_message(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab enter");
    assert!(vcx.debug_bounds("menu-key-R").is_some(), "the menu is open");
    assert!(vcx.debug_bounds("menu-key-E").is_some());
    assert!(picked(&shell, &mut vcx).is_some());
    press(&mut vcx, "escape");
    assert!(vcx.debug_bounds("menu-key-R").is_none());
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS));

    press(&mut vcx, "e");
    let editing = vcx.read_entity(&shell, |s, _| s.editing());
    assert_eq!(editing, Some(row_id(11)));
    assert_eq!(picked(&shell, &mut vcx), None);
    // The edited message keeps the keyboard.
    press(&mut vcx, "shift-tab");
    assert_eq!(picked(&shell, &mut vcx), None);
    press(&mut vcx, "escape");
    shell.update_in(&mut vcx, |s, w, cx| s.composer().focus(w, cx));

    press(&mut vcx, "shift-tab up r");
    let replying = shell.read_with(&vcx, |s, cx| s.replying(cx));
    assert!(replying.is_some());
    assert_eq!(picked(&shell, &mut vcx), None);
    assert!(in_composer(&shell, &mut vcx));
}

/// A press of the mouse elsewhere ends the pick.
#[gpui::test]
fn a_press_elsewhere_ends_the_pick(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab");
    click(&mut vcx, "composer");
    assert_eq!(picked(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("pick-hint").is_none());
}

/// The picked message goes away: what is typed next goes to the message box.
#[gpui::test]
fn a_deleted_message_gives_the_keyboard_back(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab up");
    let window = WindowKey(ch(fixtures::GENERAL));
    let key = MessageKey::Server(row_id(10));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessageRemoved { window, key },
    );
    assert_eq!(picked(&shell, &mut vcx), None);
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "x");
}

/// Messages that arrive leave the pick and the keyboard on its message, also
/// once that is far out of view.
#[gpui::test]
fn new_messages_leave_the_pick_where_it_is(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab");
    let sample = fixtures::messages(fixtures::GENERAL, 60);
    for (rev, row) in (2..).zip(sample.iter().skip(12)) {
        append(&models, &mut vcx, rev, Arc::clone(row));
    }
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS));
    press(&mut vcx, "down");
    assert_eq!(picked(&shell, &mut vcx), Some(ROWS + 1));
    press(&mut vcx, "end home");
    assert_eq!(picked(&shell, &mut vcx), Some(1));
    bounds(&mut vcx, "message-row-0");
}

/// Reading back: the newest message in view is picked, not the last one.
#[gpui::test]
fn a_reader_further_up_picks_what_shows(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let sample = fixtures::messages(fixtures::GENERAL, 60);
    for (rev, row) in (2..).zip(sample.iter().skip(12)) {
        append(&models, &mut vcx, rev, Arc::clone(row));
    }
    press(&mut vcx, "shift-tab home escape shift-tab");
    let at = picked(&shell, &mut vcx).unwrap();
    assert!((2..40).contains(&at), "{at}");
}

/// P unpins a message that was pinned since it was picked.
#[gpui::test]
fn a_key_acts_on_the_message_as_it_is_now(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MessageAction};
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads::moderate(&models, &mut vcx, 2, true);
    press(&mut vcx, "shift-tab p");
    let last = |sent: &Rc<Sent>| sent.actions.borrow().last().map(|a| a.2.clone());
    assert_eq!(last(&sent), Some(MessageAction::Pin { pinned: true }));

    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.pinned = true;
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::MessageReplaced { window, row },
    );
    press(&mut vcx, "p");
    assert_eq!(last(&sent), Some(MessageAction::Pin { pinned: false }));
}

/// The arrows go from message to message, and take the ones folded away as
/// the one line they are.
#[gpui::test]
fn the_arrows_step_over_folded_messages(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, UserId};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    // The sample's messages 9 and 10 are user 5's.
    let users = [UserId::new(5).unwrap()].into();
    apply(&models, &mut vcx, 2, DeltaKind::BlocksChanged { users });
    press(&mut vcx, "shift-tab up");
    for (key, message) in [("up", 9), ("up", 8), ("down down", 11), ("end", ROWS)] {
        press(&mut vcx, key);
        assert_eq!(picked(&shell, &mut vcx), Some(message), "{key}");
    }
}
