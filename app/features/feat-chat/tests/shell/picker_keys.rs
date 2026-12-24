//! The pickers with the keyboard, and in a window that is lower than they are.

use feat_chat::views::reaction_picker::ReactionPicker;

use super::row_keys::press;
use super::*;

fn picker(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Entity<ReactionPicker> {
    vcx.read_entity(shell, |s, _| s.reaction_picker().cloned())
        .expect("a picker is open")
}

fn first(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    let picker = picker(shell, vcx);
    vcx.read_entity(&picker, |p, _| p.shown()[0].to_string())
}

/// A press on a category, on an empty spot or on an emoji with Shift leaves
/// the keys with the search field.
#[gpui::test]
fn the_popup_still_takes_the_keys_after_a_press_in_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "emoji-button");
    for place in ["emoji-cat-food", "emoji-preview", "emoji-0"] {
        let at = bounds(&mut vcx, place).center();
        let modifiers = if place == "emoji-0" {
            gpui::Modifiers::shift()
        } else {
            gpui::Modifiers::none()
        };
        vcx.simulate_click(at, modifiers);
        vcx.run_until_parked();
        vcx.simulate_input("pizza");
        vcx.run_until_parked();
        assert_eq!(first(&shell, &mut vcx), "\u{1F355}", "after {place}");
        press(&mut vcx, "ctrl-a backspace");
    }
    press(&mut vcx, "escape");
    assert!(vcx.debug_bounds("expression-popup").is_none());
}

/// The skin tones and the category bar are a stop of Tab each, with the arrow
/// keys inside; the search field has the keys again afterwards.
#[gpui::test]
fn skin_tones_and_categories_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "emoji-button");
    press(&mut vcx, "tab enter");
    assert!(vcx.debug_bounds("skin-tones").is_some());
    press(&mut vcx, "escape");
    assert!(vcx.debug_bounds("skin-tones").is_none());
    assert!(vcx.debug_bounds("expression-popup").is_some());
    press(&mut vcx, "tab enter down down enter");
    assert!(vcx.debug_bounds("skin-tones").is_none());
    vcx.simulate_input("thumbs");
    vcx.run_until_parked();
    let thumb = first(&shell, &mut vcx);
    assert!(thumb.starts_with('\u{1F44D}') && thumb.chars().count() == 2);

    press(&mut vcx, "ctrl-a backspace tab tab right enter");
    let picker = picker(&shell, &mut vcx);
    let at = |vcx: &mut VisualTestContext| vcx.read_entity(&picker, |p, _| p.active());
    let there = at(&mut vcx).expect("the first emoji of the category");
    assert!(there > 0);
    press(&mut vcx, "right");
    assert_eq!(at(&mut vcx), Some(there + 1), "the arrows go on from it");
}

/// The picker a key asked for opens at the message, not where the pointer
/// was left.
#[gpui::test]
fn a_key_opens_the_picker_at_the_message(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let far = bounds(&mut vcx, "main-pane").top_right() + gpui::point(px(-20.), px(20.));
    vcx.simulate_mouse_move(far, None, gpui::Modifiers::none());
    shell.update_in(&mut vcx, |s, w, cx| s.composer().focus(w, cx));
    // Add Reaction comes after the row of quick reactions.
    press(&mut vcx, "shift-tab up enter down down enter");
    let row = bounds(&mut vcx, "message-row-10");
    let there = bounds(&mut vcx, "emoji-picker");
    assert!(there.left() >= row.left() && there.left() < row.left() + px(120.));
}

/// In a low window the popup and the list over the message box are no higher
/// than the room there is.
#[gpui::test]
fn the_popup_and_the_list_fit_a_low_window(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(900.), px(300.)));
    click(&mut vcx, "emoji-button");
    let popup = bounds(&mut vcx, "expression-popup");
    assert!(popup.top() >= px(0.) && popup.bottom() <= px(300.));
    let footer = bounds(&mut vcx, "emoji-preview");
    assert!(footer.bottom() <= popup.bottom());
    press(&mut vcx, "escape");

    vcx.simulate_input("@");
    vcx.run_until_parked();
    let pane = bounds(&mut vcx, "main-pane");
    let list = bounds(&mut vcx, "autocomplete");
    assert!(list.top() >= pane.top(), "{list:?} {pane:?}");
    let best = bounds(&mut vcx, "autocomplete-0");
    assert!(best.top() >= list.top() && best.bottom() <= list.bottom());
}
