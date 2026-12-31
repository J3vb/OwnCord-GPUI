//! The message search window.

use super::field as field_text;
use super::*;

fn msg(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
}

/// The sample's three hits: two in `general` (one between them in `games`,
/// which the window groups after the first `general` hit).
fn three_hits() -> SearchPage {
    fixtures::search_page(
        vec![
            hit(100, 1, "general", 1, "The lobby link for tonight"),
            hit(101, 2, "games", 2, "Who keeps closing the lobby?"),
            hit(102, 1, "general", 3, "Lobby opens at 20:00"),
        ],
        None,
    )
}

fn hit_ids(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<i64> {
    vcx.read_entity(shell, |s, _| {
        s.search_hit_ids().into_iter().map(MessageId::get).collect()
    })
}

/// A search closes the pins, and a press beside the window closes it and
/// does nothing else.
#[gpui::test]
fn a_press_beside_the_window_only_closes_it(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-window");
    assert!(vcx.debug_bounds("pins-panel").is_none());

    click(&mut vcx, "toggle-pins");
    assert!(!vcx.read_entity(&shell, |s, _| s.search_open()));
    assert!(vcx.debug_bounds("pins-panel").is_none());
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
}

/// In a narrow window the search is only a magnifier, which says what it is;
/// a field shows that itself.
#[gpui::test]
fn the_folded_search_has_a_name_on_hover(cx: &mut TestAppContext) {
    for (width, named) in [(640., true), (1280., false)] {
        let (_, _, mut vcx) = open(cx, size(px(width), px(720.)));
        let at = bounds(&mut vcx, "search").center();
        vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("tooltip").is_some(), named, "{width}");
    }
}

/// Ctrl+K over the window closes it for its own box, which closes again with
/// the same keys.
#[gpui::test]
fn ctrl_k_takes_the_window_s_place(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("gen");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-window").is_none());
    bounds(&mut vcx, "switcher");
    assert!(vcx.read_entity(&shell, |s, cx| s.switcher_text(cx) == "gen"));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("switcher").is_none());
    vcx.simulate_input("hi");
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
}

fn filter_rows(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(shell, |s, _| s.filter_rows())
        .unwrap_or_default()
}

/// An input method that starts composing while the list shows keeps its keys:
/// Tab and the arrows do not reach the list.
#[gpui::test]
fn the_filter_list_leaves_a_composition_alone(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("in:gen");
    vcx.run_until_parked();
    bounds(&mut vcx, "filter-list");
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.search_field().simulate_preedit("か", 1, window, cx);
        });
    });
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    let pick = vcx.read_entity(&shell, |s, _| s.filter_pick());
    assert_eq!(pick, Some(0), "the pick did not move");
    vcx.simulate_keystrokes("tab");
    assert_eq!(
        field_text(&shell, &mut vcx),
        "in:genか",
        "nothing completed"
    );
}

/// UI-33: the list in the window offers what fits the filter being typed;
/// Tab completes it, Enter searches and closes the list.
#[gpui::test]
fn the_filter_list_completes_what_is_typed(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none(), "nothing typed");

    vcx.simulate_input("lobby");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none(), "a plain word");
    vcx.simulate_input(" in:gen");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    let head = bounds(&mut vcx, "search-add-in:");
    assert!(list.top() >= head.bottom(), "under the head: {list:?}");
    assert_eq!(filter_rows(&shell, &mut vcx)[0], "lobby in:general ");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field_text(&shell, &mut vcx), "lobby in:general ");
    assert!(searches(&sent).is_empty(), "Tab does not search");

    // Down and Up move the pick, around the ends too.
    vcx.simulate_input("p");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field_text(&shell, &mut vcx), "lobby in:general pinned:");
    vcx.simulate_keystrokes("up down down tab enter");
    vcx.run_until_parked();
    assert_eq!(searches(&sent)[0].query, "lobby in:general pinned:false");
    assert!(vcx.debug_bounds("filter-list").is_none());
    assert_eq!(hit_ids(&shell, &mut vcx).len(), 3);

    // The keys belong to the results now.
    vcx.simulate_keystrokes("down");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(1));
}

/// The pick goes around at both ends of the results, as in the current
/// client.
#[gpui::test]
fn the_pick_goes_around_the_results(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    let mut after = |key: &'static str| {
        vcx.simulate_keystrokes(key);
        vcx.read_entity(&shell, |s, _| s.search_pick())
    };
    assert_eq!(after("up"), Some(2));
    assert_eq!(after("up"), Some(1));
    assert_eq!(after("down"), Some(2));
    assert_eq!(after("down"), Some(0));
}

/// A click completes a row at the caret and keeps the words after it; a
/// caret that moved since the list was drawn types nothing.
#[gpui::test]
fn a_clicked_filter_row_lands_at_the_caret(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("has:");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    let row = bounds(&mut vcx, "filter-row-1");
    assert!(row.left() >= list.left() && row.right() <= list.right());
    click(&mut vcx, "filter-row-1");
    vcx.run_until_parked();
    assert_eq!(field_text(&shell, &mut vcx), "has:image ");

    vcx.simulate_input("fr");
    vcx.simulate_keystrokes("left");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(
        field_text(&shell, &mut vcx),
        "has:image fr",
        "the caret moved"
    );
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field_text(&shell, &mut vcx), "has:image from:r");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-window").is_none());
}

/// A small window still shows the whole filter list.
#[gpui::test]
fn the_filter_list_fits_a_small_window(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx) = open(cx, size(px(640.), px(480.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("from:");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    assert!(
        list.left() >= px(0.) && list.right() <= px(640.) && list.bottom() <= px(480.),
        "{list:?}"
    );
}

/// Ctrl+F on the open window keeps its words; a window closed and opened
/// again starts empty.
#[gpui::test]
fn the_words_last_as_long_as_the_window(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby");
    vcx.simulate_keystrokes("ctrl-f");
    assert_eq!(field_text(&shell, &mut vcx), "lobby");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-window").is_none());
    vcx.simulate_keystrokes("ctrl-f");
    assert_eq!(field_text(&shell, &mut vcx), "");
}

/// UI-09: Ctrl+F opens the window under the header's box, with the hits
/// grouped by channel over the chat. The member list stays.
#[gpui::test]
fn ctrl_f_searches_messages_in_a_window(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby from:fox");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("switcher").is_none());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();

    let asked = searches(&sent);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].query, "lobby from:fox");
    assert_eq!(asked[0].sort, SearchSort::Recent, "newest is the default");
    assert_eq!(asked[0].channel, None, "the whole server is the default");
    assert_eq!(sent.searches.borrow()[0].0, session());

    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);
    let window = bounds(&mut vcx, "search-window");
    assert_eq!(window.size.width, px(640.));
    assert!(window.top() >= bounds(&mut vcx, "header-search").bottom());
    bounds(&mut vcx, "member-list");
    bounds(&mut vcx, "search-group-0");
    bounds(&mut vcx, "search-group-1");
    assert!(vcx.debug_bounds("search-group-2").is_none());
    for name in ["search-hit-0", "search-hit-1", "search-hit-2"] {
        bounds(&mut vcx, name);
    }
    bounds(&mut vcx, "search-hit-selected");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-window").is_none());
}

/// The top bar's button opens the window under itself; the words are searched
/// for once typing pauses, not at every key.
#[gpui::test]
fn typing_searches_once_it_pauses(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    script(&sent, 0, Ok(three_hits()));
    click(&mut vcx, "search");
    let window = bounds(&mut vcx, "search-window");
    assert!(window.top() >= bounds(&mut vcx, "search").bottom());
    let pause = |vcx: &mut VisualTestContext, ms| {
        vcx.executor().advance_clock(Duration::from_millis(ms));
        vcx.run_until_parked();
    };
    vcx.simulate_input("lo");
    pause(&mut vcx, 200);
    vcx.simulate_input("bby");
    pause(&mut vcx, 200);
    assert!(searches(&sent).is_empty(), "still typing");
    pause(&mut vcx, 100);
    assert_eq!(searches(&sent).len(), 1);
    assert_eq!(searches(&sent)[0].query, "lobby");

    // Two searches made this way stay half a second apart.
    vcx.simulate_input("s");
    pause(&mut vcx, 300);
    assert_eq!(searches(&sent).len(), 1);
    pause(&mut vcx, 200);
    assert_eq!(searches(&sent)[1].query, "lobbys");
}

/// The search made once typing pauses takes the list of a finished filter
/// away, so the arrows are the results'. A half typed one keeps its list.
#[gpui::test]
fn a_pause_closes_only_a_finished_filter_s_list(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    script(&sent, 0, Ok(three_hits()));
    let pause = |vcx: &mut VisualTestContext| {
        vcx.executor().advance_clock(Duration::from_millis(600));
        vcx.run_until_parked();
    };
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby in:gen");
    pause(&mut vcx);
    assert_eq!(searches(&sent).len(), 1);
    bounds(&mut vcx, "filter-list");

    vcx.simulate_input("eral");
    pause(&mut vcx);
    assert_eq!(searches(&sent)[1].query, "lobby in:general");
    assert!(vcx.debug_bounds("filter-list").is_none());
    vcx.simulate_keystrokes("down");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(1));
}

/// A click and Enter open a hit: its channel opens, the list is asked to
/// jump to the message and the window stays, with the keys in its field.
#[gpui::test]
fn a_hit_opens_its_channel_and_jumps(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);

    // Click: the `games` hit is third in the list.
    click(&mut vcx, "search-hit-2");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(
        sent.jumps.borrow().as_slice(),
        [(session(), WindowKey(ch(2)), msg(101))]
    );
    bounds(&mut vcx, "search-window");

    // Keys: Up and Down pick, Enter opens.
    vcx.simulate_keystrokes("up up enter");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(0));
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
    assert_eq!(
        sent.jumps.borrow().last().map(|j| (j.1, j.2)),
        Some((WindowKey(ch(1)), msg(100)))
    );

    assert_eq!(
        searches(&sent).len(),
        1,
        "Enter on the same words does not search again"
    );
}

/// A hit in a thread opens the thread beside its parent channel, at the
/// message; the window stays.
#[gpui::test]
fn a_thread_hit_opens_the_thread_and_jumps(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    script(&sent, 0, Ok(thread_hit()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    bounds(&mut vcx, "search-window");
    assert_eq!(
        sent.jumps.borrow().as_slice(),
        [(session(), WindowKey(ch(50)), msg(103))]
    );
    assert!(
        sent.thread_reads.borrow().is_empty(),
        "a known thread is not read"
    );
}

/// A thread the client does not know is read first. One that is gone says
/// so and the results stay; one that arrives after the viewer went to
/// another channel does not open.
#[gpui::test]
fn a_hit_in_an_unknown_thread_reads_it_first(cx: &mut TestAppContext) {
    use owncord_client::types::JumpLanding;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(thread_hit()));
    search_for(&mut vcx, "lobby");

    sent.thread_landing.set(Some(JumpLanding::Gone));
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    assert_eq!(sent.thread_reads.borrow().as_slice(), [ch(50)]);
    bounds(&mut vcx, "search-window");
    thread_delta(&models, &mut vcx, 2, vec![]);
    assert_eq!(thread_shown(&shell, &mut vcx), None);

    // Read, but the viewer leaves before it arrives.
    sent.thread_landing.set(Some(JumpLanding::Found));
    click(&mut vcx, "search-hit-0");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(sent.jumps.borrow().is_empty());

    // Read, and it arrives.
    thread_delta(&models, &mut vcx, 4, vec![]);
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    thread_delta(&models, &mut vcx, 5, vec![map_vote(false)]);
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert_eq!(
        sent.jumps.borrow().as_slice(),
        [(session(), WindowKey(ch(50)), msg(103))]
    );
    // The search goes on: what is typed is not meant for the thread.
    vcx.simulate_input("x");
    vcx.run_until_parked();
    assert_eq!(field_text(&shell, &mut vcx), "lobbyx");
}

fn thread_hit() -> SearchPage {
    let mut hit = hit(103, 50, "Map vote", 4, "lobby rules");
    hit.thread_parent_id = Some(ch(fixtures::GENERAL));
    fixtures::search_page(vec![hit], None)
}

/// Changing the sort or the scope asks again with the right request; a
/// reply to the search it replaced never shows.
#[gpui::test]
fn sort_and_scope_rerun_and_a_stale_reply_is_dropped(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // The first search is slow; the second answers at once.
    script(
        &sent,
        100,
        Ok(fixtures::search_page(
            vec![hit(1, 1, "general", 1, "old lobby")],
            None,
        )),
    );
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(2, 1, "general", 1, "new lobby")],
            None,
        )),
    );
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(3, 1, "general", 1, "scoped lobby")],
            None,
        )),
    );
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-searching");
    assert_eq!(hit_ids(&shell, &mut vcx), Vec::<i64>::new());

    click(&mut vcx, "search-sort-best");
    assert_eq!(hit_ids(&shell, &mut vcx), [2]);
    vcx.executor().advance_clock(Duration::from_millis(200));
    vcx.run_until_parked();
    assert_eq!(
        hit_ids(&shell, &mut vcx),
        [2],
        "the slow reply came too late"
    );

    click(&mut vcx, "search-scope-channel");
    assert_eq!(hit_ids(&shell, &mut vcx), [3]);
    let asked = searches(&sent);
    assert_eq!(asked.len(), 3);
    assert_eq!(
        (asked[0].sort, asked[0].channel),
        (SearchSort::Recent, None)
    );
    assert_eq!(
        (asked[1].sort, asked[1].channel),
        (SearchSort::Relevance, None)
    );
    assert_eq!(
        (asked[2].sort, asked[2].channel),
        (SearchSort::Relevance, Some(ch(1)))
    );
    assert!(asked.iter().all(|r| r.query == "lobby"));
}

/// A failure says so and has Retry, which asks the same again.
#[gpui::test]
fn a_failed_search_offers_retry(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Err(SearchFailure::Network));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-failed");
    assert_eq!(hit_ids(&shell, &mut vcx), Vec::<i64>::new());
    click(&mut vcx, "search-retry");
    assert!(vcx.debug_bounds("search-failed").is_none());
    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);
    assert_eq!(searches(&sent).len(), 2);
    assert_eq!(searches(&sent)[0], searches(&sent)[1], "the same search");
}

/// A hit written by a webhook or brought over from elsewhere carries the
/// label its message has; a member's carries none.
#[gpui::test]
fn a_hit_without_a_member_author_is_labelled(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let mut page = three_hits();
    page.results[0].webhook_author = Some(owncord_client::types::WebhookAuthor {
        webhook_id: None,
        name: "CI".into(),
        avatar_id: None,
    });
    page.results[1].imported_author = Some(owncord_client::types::ImportedAuthor {
        name: "Ann".into(),
        color: None,
    });
    script(&sent, 0, Ok(page));
    search_for(&mut vcx, "lobby");
    let tags = ["search-hit-tag-0", "search-hit-tag-1", "search-hit-tag-2"]
        .map(|s| vcx.debug_bounds(s).is_some());
    assert_eq!(tags.iter().filter(|t| **t).count(), 2);
}

/// The words of a hit from a blocked user are replaced, and come back when
/// the user is unblocked while the results are open.
#[gpui::test]
fn a_hit_from_a_blocked_user_hides_its_words(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    let hidden = |vcx: &mut VisualTestContext| {
        [
            "search-hit-blocked-0",
            "search-hit-blocked-1",
            "search-hit-blocked-2",
        ]
        .map(|s| vcx.debug_bounds(s).is_some())
    };
    assert_eq!(hidden(&mut vcx), [false; 3]);
    vcx.update(|_, cx| {
        fixtures::set_blocks(
            &models,
            session(),
            vec![owncord_client::types::UserId::new(3).unwrap()],
            cx,
        );
    });
    vcx.run_until_parked();
    assert_eq!(hidden(&mut vcx).iter().filter(|h| **h).count(), 1);
    vcx.update(|_, cx| fixtures::set_blocks(&models, session(), vec![], cx));
    vcx.run_until_parked();
    assert_eq!(hidden(&mut vcx), [false; 3]);
}

/// No results, too many searches, an unfinished filter, too broad.
#[gpui::test]
fn the_other_states_read_as_designed(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(fixtures::search_page(Vec::new(), None)));
    script(&sent, 0, Err(SearchFailure::RateLimited));
    script(&sent, 0, Err(SearchFailure::BadQuery));
    let many = (1..=i64::from(SEARCH_PAGE))
        .map(|n| hit(n, 1, "general", 1, "lobby"))
        .collect();
    script(&sent, 0, Ok(fixtures::search_page(many, None)));

    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-none");
    click(&mut vcx, "search-sort-best");
    bounds(&mut vcx, "search-failed");
    bounds(&mut vcx, "search-retry");
    click(&mut vcx, "search-sort-newest");
    bounds(&mut vcx, "search-bad-filter");
    assert!(vcx.debug_bounds("search-retry").is_none());
    click(&mut vcx, "search-sort-best");
    bounds(&mut vcx, "search-too-broad");
    assert!(vcx.debug_bounds("search-load-more").is_none());
}

/// Edge case: a page that fails after the first keeps the hits and offers
/// Retry under them; Load more asks newest first, before the cursor.
#[gpui::test]
fn more_pages_load_and_a_failed_page_retries(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(9, 1, "general", 1, "lobby")],
            Some(9),
        )),
    );
    script(&sent, 0, Err(SearchFailure::Network));
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(8, 1, "general", 2, "lobby")],
            None,
        )),
    );
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-load-more");
    click(&mut vcx, "search-load-more");
    bounds(&mut vcx, "search-more-failed");
    assert_eq!(hit_ids(&shell, &mut vcx), [9], "the first page stays");
    click(&mut vcx, "search-retry");
    assert_eq!(hit_ids(&shell, &mut vcx), [9, 8]);
    assert!(vcx.debug_bounds("search-load-more").is_none());
    let asked = searches(&sent);
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[1], asked[2]);
    assert_eq!(
        (asked[1].sort, asked[1].before),
        (SearchSort::Recent, Some(msg(9)))
    );
}

/// Escape closes the window from its field and from its buttons, and the
/// keys go back to the composer.
#[gpui::test]
fn escape_closes_the_window(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    for from_button in [false, true] {
        script(&sent, 0, Ok(three_hits()));
        search_for(&mut vcx, "lobby");
        if from_button {
            click(&mut vcx, "search-sort-newest");
        }
        vcx.simulate_keystrokes("escape");
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("search-window").is_none(), "{from_button}");
    }
    vcx.simulate_input("hi");
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
}

/// A result names who it mentions, and the hits of a direct message stand
/// under its title, which the server does not send.
#[gpui::test]
fn the_results_use_the_names_the_chat_uses(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::set_dms(
            &models,
            session(),
            vec![fixtures::dm(70, "robin", 7, "")],
            cx,
        );
    });
    let hits = vec![
        hit(100, 1, "general", 1, "**lobby** for <@2>"),
        hit(101, 70, "", 7, "lobby?"),
        hit(102, 71, "", 8, "the lobby"),
    ];
    script(&sent, 0, Ok(fixtures::search_page(hits, None)));
    search_for(&mut vcx, "lobby");
    let groups: Vec<(String, Vec<String>)> = vcx
        .read_entity(&shell, |s, cx| s.search_groups(cx))
        .into_iter()
        .map(|(header, words)| (header.to_string(), words))
        .collect();
    assert_eq!(groups[0].1, ["lobby for @fox"]);
    let titles: Vec<&str> = groups.iter().map(|(title, _)| title.as_str()).collect();
    assert_eq!(titles, ["#general", "@robin", "Direct message"]);
}
