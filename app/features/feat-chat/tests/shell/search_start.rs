//! The row of Ctrl+K that searches the messages (UI-09), and the filter
//! words of the search window.

use super::*;

fn page(texts: &[&str]) -> SearchPage {
    let hits = (100..).zip(texts);
    let hits = hits.map(|(id, text)| hit(id, 1, "general", 1, text));
    fixtures::search_page(hits.collect(), None)
}

fn queries(sent: &Rc<Sent>) -> Vec<String> {
    searches(sent).into_iter().map(|r| r.query).collect()
}

/// Something typed to jump to can be searched in the messages instead: with
/// Ctrl+Enter, with a click, or with the arrow keys and Enter.
#[gpui::test]
fn the_words_typed_to_jump_search_the_messages(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("search-messages").is_none(),
        "nothing typed, nothing to search"
    );
    vcx.simulate_input("general");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-result-0");
    bounds(&mut vcx, "search-messages");
    script(&sent, 0, Ok(page(&["the general idea"])));
    vcx.simulate_keystrokes("ctrl-enter");
    vcx.run_until_parked();
    assert_eq!(queries(&sent), ["general"]);
    bounds(&mut vcx, "search-window");
    assert_eq!(field(&shell, &mut vcx), "general", "the words stay");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)), "no jump");

    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("music");
    vcx.run_until_parked();
    click(&mut vcx, "search-messages");
    assert_eq!(queries(&sent), ["general", "music"]);

    // One row for the channel, then the one for the messages.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("photos");
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(queries(&sent), ["general", "music", "photos"]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)), "no jump");
}

/// Edge case: no place has such a name. The row is the only one left, so
/// Enter searches the messages.
#[gpui::test]
fn words_that_match_no_place_search_with_enter(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zzz");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("jump-result-0").is_none());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(queries(&sent), ["zzz"]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
}

/// A filter button joins its word to the words, and the list for it opens.
#[gpui::test]
fn a_filter_joins_the_words(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby");
    vcx.run_until_parked();
    click(&mut vcx, "search-add-in:");
    assert_eq!(field(&shell, &mut vcx), "lobby in:");
    bounds(&mut vcx, "filter-list");
    vcx.simulate_input("gen");
    vcx.simulate_keystrokes("tab enter");
    vcx.run_until_parked();
    assert_eq!(queries(&sent), ["lobby in:general"]);
}

/// Edge case: a single character is too little to search. The window says so
/// in place of the results of before; an empty field shows nothing.
#[gpui::test]
fn too_few_characters_say_so(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(page(&["The lobby link"])));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-hit-0");
    vcx.simulate_keystrokes("backspace backspace backspace backspace backspace");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-results").is_none());
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    bounds(&mut vcx, "search-too-short");
    assert!(vcx.debug_bounds("search-hit-0").is_none());
    assert_eq!(queries(&sent), ["lobby"]);
    vcx.simulate_input("y");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-too-short").is_none());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(queries(&sent), ["lobby", "xy"]);
    assert_eq!(field(&shell, &mut vcx), "xy");
}
