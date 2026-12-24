//! What stands over the results of a message search, and the picked one.

use super::row_keys::press as keys;
use super::*;

/// The hits of a DM stand under the other person's name, not under a "#"
/// with nothing after it, also when the DM is not in the list any more.
#[gpui::test]
fn the_hits_of_a_dm_stand_under_its_name(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        let dm = fixtures::dm(40, "heron", 5, "the lobby");
        fixtures::set_dms(&models, session(), vec![dm], cx);
    });
    let page = fixtures::search_page(
        vec![
            hit(100, 1, "general", 1, "lobby"),
            hit(101, 40, "", 5, "the lobby"),
            hit(102, 40, "", 5, "lobby?"),
            hit(103, 41, "", 3, "in the lobby"),
        ],
        None,
    );
    script(&sent, 0, Ok(page));
    search_for(&mut vcx, "lobby");
    let groups = vcx.read_entity(&shell, |s, cx| s.search_groups(cx));
    let headings: Vec<_> = groups.into_iter().map(|(header, _)| header).collect();
    assert_eq!(
        headings,
        [
            "# general \u{b7} 1",
            "heron \u{b7} 2",
            "Direct message \u{b7} 1"
        ]
    );
    bounds(&mut vcx, "search-group-2");
}

/// Enter on a button of the panel presses that button; on the panel itself
/// it opens the picked hit.
#[gpui::test]
fn enter_on_a_button_of_the_panel_opens_no_hit(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let page = || {
        let hits = vec![
            hit(100, 1, "general", 1, "lobby"),
            hit(101, 1, "general", 2, "lobby"),
        ];
        Ok(fixtures::search_page(hits, None))
    };
    script(&sent, 0, page());
    script(&sent, 0, page());
    search_for(&mut vcx, "lobby");
    // Close, Whole server, the channel, Newest, Best.
    click(&mut vcx, "search-count");
    keys(&mut vcx, "tab tab tab tab tab enter");
    assert_eq!(
        searches(&sent).last().map(|s| s.sort),
        Some(SearchSort::Relevance)
    );
    assert!(jumps(&sent).is_empty());

    click(&mut vcx, "search-count");
    keys(&mut vcx, "down enter");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(1));
    assert_eq!(jumps(&sent).len(), 1);
}

/// Older hits join the groups above the picked one, which stays the pick.
#[gpui::test]
fn load_more_keeps_the_picked_hit(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let first = vec![
        hit(9, 1, "general", 1, "lobby"),
        hit(8, 2, "games", 2, "lobby"),
    ];
    let older = vec![
        hit(7, 1, "general", 1, "lobby"),
        hit(6, 1, "general", 1, "lobby"),
    ];
    script(&sent, 0, Ok(fixtures::search_page(first, Some(8))));
    script(&sent, 0, Ok(fixtures::search_page(older, None)));
    search_for(&mut vcx, "lobby");
    let picked = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, _| {
            s.search_hit_ids()[s.search_pick().unwrap()].get()
        })
    };
    click(&mut vcx, "search-count");
    vcx.simulate_keystrokes("down");
    assert_eq!(picked(&mut vcx), 8);
    click(&mut vcx, "search-load-more");
    assert_eq!(picked(&mut vcx), 8);
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(3));
}
