//! Keys and clicks that must land in the right place.

use super::editing::box_text;
use super::*;

#[gpui::test]
fn enter_sends_once_the_caret_has_left_the_suggested_word(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("hello @");
    vcx.run_until_parked();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            s.message_box().read(cx).autocomplete_rows().is_some()
        })
    };
    assert!(listed(&mut vcx));
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    assert!(!listed(&mut vcx));
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.sends.borrow().len(), 1);
}

#[gpui::test]
fn a_refused_follow_says_so(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    sent.thread_outcome.set(Some(ActionOutcome::NotSent));
    click(&mut vcx, "thread-follow");
    assert!(
        toast_texts(&mut vcx)
            .iter()
            .any(|t| t == "Not connected. Try again when you're back online.")
    );
}

/// A key in the composer draws neither the sidebar, the member list nor the
/// messages again; a change they show does.
#[gpui::test]
fn the_heavy_parts_are_drawn_again_only_on_a_change(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MemberRow, UserId};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let draws = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, cx| s.draws(cx));
    vcx.simulate_input("h");
    let typed = draws(&mut vcx);
    vcx.simulate_input("ello there");
    assert_eq!(draws(&mut vcx), typed);

    // Somebody in a voice channel, in the list and among the authors.
    let fox = UserId::new(2).unwrap();
    let row = MemberRow::new(fox, "fox").with_display_name(Some("fox cooper"));
    let named = DeltaKind::MemberChanged { row: Arc::new(row) };
    apply(&models, &mut vcx, 90, named);
    let changed = draws(&mut vcx);
    assert!(
        changed.iter().zip(typed).all(|(now, was)| *now > was),
        "{typed:?} {changed:?}"
    );
}

/// A display name that begins with the username would find the same member
/// again in the text a pick put in.
#[gpui::test]
fn a_pick_shuts_the_list_until_the_text_there_changes(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MemberRow, UserId};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = MemberRow::new(UserId::new(2).unwrap(), "fox").with_display_name(Some("fox cooper"));
    let delta = DeltaKind::MemberChanged { row: Arc::new(row) };
    apply(&models, &mut vcx, 90, delta);
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(rows(&shell, &mut vcx), None);
    assert!(sent.sends.borrow().is_empty());

    // A letter typed and taken back leaves the pick as it was.
    vcx.simulate_input("x");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);

    // Taking the space away edits the pick: the list is back.
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.sends.borrow().last().map(|(_, _, t)| t.clone());
    assert_eq!(last.as_deref(), Some("hey <@2>"));
}

/// Typing after a press in the thread is for the thread, not the channel.
#[gpui::test]
fn typing_after_a_press_in_the_thread_goes_to_its_box(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-title");
    vcx.simulate_input("sure");
    vcx.run_until_parked();
    assert_eq!(box_text(&shell, &mut vcx), "");
    let (thread, typed) = vcx.read_entity(&shell, |s, cx| {
        let panel = s.thread_panel().read(cx);
        (panel.thread(), panel.composer().value(cx).to_string())
    });
    assert_eq!(typed, "sure");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.sends.borrow().last().map(|(_, c, t)| (*c, t.clone()));
    assert_eq!(last, thread.map(|c| (c, "sure".to_owned())));
}

/// Ctrl+K with nothing typed starts with where the user was before, so
/// Enter goes back.
#[gpui::test]
fn ctrl_k_and_enter_go_back(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let jump = |query: &str, vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("ctrl-k");
        vcx.simulate_input(query);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    };
    jump("music", &mut vcx);
    jump("games", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    jump("", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    jump("", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
}
