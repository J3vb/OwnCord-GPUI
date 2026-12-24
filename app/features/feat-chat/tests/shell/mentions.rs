//! The completion list.

use super::*;

/// `@` lists members; Tab puts the pick in place of the token, and the send
/// carries the member's id token (UI-30).
#[gpui::test]
fn the_at_list_picks_a_member_and_sends_its_id(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));
    assert!(vcx.debug_bounds("autocomplete-0").is_some());
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_input("and @foxy");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.sends.borrow().last().map(|(_, _, t)| t.clone());
    assert_eq!(last.as_deref(), Some("hey <@2> and @foxy"));
}

/// Down moves the highlight, Escape closes the list until the token
/// changes, and `#` lists channels; Enter picks rather than sends.
#[gpui::test]
fn the_list_moves_closes_and_completes_channels(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("@");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx).map(|r| r.len()), Some(5));
    vcx.simulate_keystrokes("down down up");
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.message_box().read(cx).autocomplete_pick()),
        Some(1)
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_input("o");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None, "same token, still closed");
    vcx.simulate_input(" #gen");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["#general".to_owned()]));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "@o #general ");
    assert!(sent.sends.borrow().is_empty());
}

/// Another word has other rows, so typing on goes back to the best match; a
/// change that leaves the word alone keeps the row.
#[gpui::test]
fn typing_on_goes_back_to_the_first_row(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    let pick = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.message_box().read(cx).autocomplete_pick())
    };
    vcx.simulate_input("#");
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    assert_eq!(pick(&mut vcx), Some(1));
    // The caret goes round and comes back to the same word.
    vcx.simulate_keystrokes("left right");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down");
    vcx.simulate_input("e");
    vcx.run_until_parked();
    assert!(rows(&shell, &mut vcx).is_some_and(|r| r.len() > 1));
    assert_eq!(pick(&mut vcx), Some(0));
}

/// A pick after the caret left the token puts nothing in; `:` lists emoji.
#[gpui::test]
fn a_pick_away_from_the_token_does_nothing(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hi @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi @fo");
    assert_eq!(rows(&shell, &mut vcx), None);

    // With no list, Tab moved on to the next control.
    vcx.update(|window, cx| shell.read(cx).composer().clone().focus(window, cx));
    vcx.simulate_keystrokes("end");
    vcx.simulate_input(" :thumbsu");
    vcx.run_until_parked();
    assert_eq!(
        rows(&shell, &mut vcx)
            .and_then(|r| r.first().cloned())
            .as_deref(),
        Some("👍")
    );
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi @fo 👍 ");
}

/// A channel switch closes the list, and its draft's token opens it again
/// on the way back; keys of a composing input method are left alone.
#[gpui::test]
fn the_list_follows_the_channel_and_leaves_ime_keys(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    assert!(rows(&shell, &mut vcx).is_some());
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_keystrokes("down");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(fixtures::GENERAL), cx)));
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));

    // Keys of a composing input method do not move the list.
    vcx.simulate_input(" @");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx).map(|r| r.len()), Some(5));
    preedit(&shell, &mut vcx, "ｘ", 1);
    vcx.simulate_keystrokes("down");
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.message_box().read(cx).autocomplete_pick()),
        Some(0)
    );
}
