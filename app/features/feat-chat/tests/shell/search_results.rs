//! What stands over the hits of a message search, and the picked one.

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
    assert_eq!(headings, ["#general", "@heron", "Direct message"]);
    bounds(&mut vcx, "search-group-2");
}

/// Enter on a button of the window presses that button; in the field it
/// opens the picked hit.
#[gpui::test]
fn enter_on_a_button_of_the_window_opens_no_hit(cx: &mut TestAppContext) {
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
    // The channel, Whole server, four filters, Newest, Best.
    keys(&mut vcx, "tab tab tab tab tab tab tab tab enter");
    assert_eq!(
        searches(&sent).last().map(|s| s.sort),
        Some(SearchSort::Relevance)
    );
    assert!(jumps(&sent).is_empty());

    vcx.simulate_keystrokes("ctrl-f down enter");
    vcx.run_until_parked();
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
    vcx.simulate_keystrokes("down");
    assert_eq!(picked(&mut vcx), 8);
    click(&mut vcx, "search-load-more");
    assert_eq!(picked(&mut vcx), 8);
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(3));
}

/// Of many hits only those near the view are built, and the picked one comes
/// into view with the keys and stays there while more are loaded.
#[gpui::test]
fn many_hits_are_built_only_in_view(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let page = |from: i64, next| {
        let hits = (0..50).map(|n| hit(from - n, 1 + n % 2, "general", 1, "lobby"));
        fixtures::search_page(hits.collect(), next)
    };
    script(&sent, 0, Ok(page(1_000, Some(951))));
    script(&sent, 0, Ok(page(950, None)));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-hit-0");
    assert!(vcx.debug_bounds("search-hit-49").is_none());
    let view = bounds(&mut vcx, "search-results");
    for at in 1..50 {
        vcx.simulate_keystrokes("down");
        vcx.run_until_parked();
        let row = bounds(&mut vcx, "search-hit-selected");
        assert!(
            row.top() >= view.top() && row.bottom() <= view.bottom(),
            "{at}"
        );
    }
    assert!(vcx.debug_bounds("search-hit-0").is_none());
    let last = vcx.read_entity(&shell, |s, _| s.search_hit_ids()[49]);

    for _ in 0..20 {
        vcx.simulate_event(ScrollEvent {
            position: view.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-200.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    click(&mut vcx, "search-load-more");
    let (picked, count) = vcx.read_entity(&shell, |s, _| {
        let ids = s.search_hit_ids();
        (ids[s.search_pick().unwrap()], ids.len())
    });
    assert_eq!((picked, count), (last, 100));
    assert!(vcx.debug_bounds("search-hit-0").is_none());
}
