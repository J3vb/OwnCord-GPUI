//! Message search.

use super::*;

fn msg(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
}

/// The sample's three hits: two in `general` (one between them in `games`,
/// which the panel groups after the first `general` hit).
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

/// A search closes the pins; pins opened later float over the results, which
/// stay.
#[gpui::test]
fn the_pins_float_over_the_results(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-panel");
    assert!(vcx.debug_bounds("pins-panel").is_none());

    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    assert!(vcx.read_entity(&shell, |s, _| s.search_panel_open()));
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

/// The member toggle over the results shows the member list at once: as an
/// overlay in a medium window, and docked even when it was hidden before.
#[gpui::test]
fn the_member_toggle_replaces_the_results(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-overlay");
    click(&mut vcx, "toggle-members");
    assert!(vcx.debug_bounds("search-overlay").is_none());
    bounds(&mut vcx, "member-overlay");

    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    if vcx.debug_bounds("member-list").is_some() {
        click(&mut vcx, "toggle-members");
    }
    assert!(vcx.debug_bounds("member-list").is_none(), "hidden first");
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "toggle-members");
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");
}

/// Ctrl+K over open results jumps; a click into the field keeps it so.
#[gpui::test]
fn a_click_keeps_the_jump_search_over_open_results(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("gen");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
    click(&mut vcx, "search");
    bounds(&mut vcx, "jump-results");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "gen");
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
    assert_eq!(field(&shell, &mut vcx), "in:genか", "nothing completed");
}

/// UI-33: the list under the field offers what fits the filter being typed;
/// Tab completes it, Enter searches and closes the list.
#[gpui::test]
fn the_filter_list_completes_what_is_typed(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    let under = bounds(&mut vcx, "search").bottom();
    assert!(list.top() >= under, "the list covers the field: {list:?}");
    assert_eq!(filter_rows(&shell, &mut vcx).len(), 8, "the filter words");

    vcx.simulate_input("lobby in:gen");
    vcx.run_until_parked();
    assert_eq!(filter_rows(&shell, &mut vcx)[0], "lobby in:general ");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "lobby in:general ");
    assert!(searches(&sent).is_empty(), "Tab does not search");

    // Down and Up move the pick, around the ends too.
    vcx.simulate_keystrokes("down down up up up tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "lobby in:general pinned:");
    vcx.simulate_keystrokes("tab enter");
    vcx.run_until_parked();
    assert_eq!(searches(&sent)[0].query, "lobby in:general pinned:true");
    assert!(vcx.debug_bounds("filter-list").is_none());
    assert_eq!(hit_ids(&shell, &mut vcx).len(), 3);

    // The keys belong to the results now.
    vcx.simulate_keystrokes("down");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(1));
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
    assert_eq!(field(&shell, &mut vcx), "has:image ");

    vcx.simulate_input("fr");
    vcx.simulate_keystrokes("left");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "has:image fr", "the caret moved");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "has:image from:r");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none());
}

/// The jump search has no filter list, and a small window still shows the
/// whole of it.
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
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("from:");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none());
}

/// A click into the field keeps the words of a message search, while they
/// are typed and while their results are open.
#[gpui::test]
fn a_click_into_a_message_search_keeps_its_words(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby");
    click(&mut vcx, "search");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "lobby");
    vcx.simulate_keystrokes("enter escape");
    vcx.run_until_parked();
    click(&mut vcx, "search");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "lobby");
    assert!(vcx.debug_bounds("jump-results").is_none());
}

/// UI-09 and UI-32: Ctrl+F searches messages instead of jumping, and the
/// results open in the right panel (380 px, in place of the member list),
/// grouped by channel, with a chip for the filter and the count.
#[gpui::test]
fn ctrl_f_searches_messages_into_a_grouped_panel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby from:fox");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-results").is_none(),
        "message search lists no jump targets"
    );
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();

    let asked = searches(&sent);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].query, "lobby from:fox");
    assert_eq!(asked[0].sort, SearchSort::Recent, "newest is the default");
    assert_eq!(asked[0].channel, None, "the whole server is the default");
    assert_eq!(sent.searches.borrow()[0].0, session());

    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);
    assert_eq!(bounds(&mut vcx, "search-panel").size.width, px(380.));
    assert!(
        vcx.debug_bounds("member-list").is_none(),
        "it takes the list's place"
    );
    bounds(&mut vcx, "search-group-0");
    bounds(&mut vcx, "search-group-1");
    assert!(vcx.debug_bounds("search-group-2").is_none());
    for name in ["search-hit-0", "search-hit-1", "search-hit-2"] {
        bounds(&mut vcx, name);
    }
    bounds(&mut vcx, "search-chip-0");
    bounds(&mut vcx, "search-count");
    bounds(&mut vcx, "search-hit-selected");

    // Escape leaves the field; the panel stays until its X.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    bounds(&mut vcx, "search-panel");
    click(&mut vcx, "search-close");
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");

    // Ctrl+K still jumps.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
}

/// A click and Enter open a hit: its channel opens and the window is asked
/// to jump to the message.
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

    // Keys: Ctrl+F brings the words back, Up and Down pick, Enter opens.
    vcx.simulate_keystrokes("ctrl-f up up enter");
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

/// A hit in a thread opens the thread beside its parent channel, in the
/// results' place, at the message.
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
    assert!(vcx.debug_bounds("search-panel").is_none());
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
    bounds(&mut vcx, "search-panel");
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
    bounds(&mut vcx, "search-spinner");
    bounds(&mut vcx, "search-skeleton-0");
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

/// 32S: a failure shows its state; the first has Retry, which asks again.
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

/// 32S: no results, too many searches, an unfinished filter, too broad.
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
    bounds(&mut vcx, "search-rate-limited");
    assert!(vcx.debug_bounds("search-retry").is_none());
    click(&mut vcx, "search-sort-newest");
    bounds(&mut vcx, "search-bad-filter");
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
    click(&mut vcx, "search-more-retry");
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

/// Removing a filter chip takes it out of the field and searches again.
#[gpui::test]
fn removing_a_chip_edits_the_query_and_searches_again(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby from:fox has:link");
    bounds(&mut vcx, "search-chip-1");
    click(&mut vcx, "search-chip-remove-0");
    let field = vcx.read_entity(&shell, |s, cx| s.search_text(cx));
    assert_eq!(field, "lobby has:link");
    assert_eq!(searches(&sent)[1].query, "lobby has:link");
    assert!(vcx.debug_bounds("search-chip-1").is_none());
}

/// Below 1280 px the panel opens over the chat, as the member list does.
#[gpui::test]
fn the_panel_is_an_overlay_in_a_medium_window(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-overlay");
    bounds(&mut vcx, "search-hit-0");
}

/// Closing the results (X) leaves message-search mode: the field jumps again.
#[gpui::test]
fn a_click_searches_messages_and_ctrl_k_jumps_after_the_panel_closes(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-close");
    click(&mut vcx, "search");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("jump-results").is_none());
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
}

/// Escape closes the panel when the focus is in it; in the field it only
/// leaves the field. Below 1280 px (an overlay) Escape anywhere closes it.
#[gpui::test]
fn escape_closes_the_panel_from_inside_it(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("escape");
    bounds(&mut vcx, "search-panel");
    // A press on the panel's own surface gives it the focus.
    let count = bounds(&mut vcx, "search-count");
    vcx.simulate_click(count.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");
}

#[gpui::test]
fn escape_closes_the_overlay_panel_anywhere(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("escape");
    bounds(&mut vcx, "search-overlay");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-overlay").is_none());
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
    assert_eq!(
        titles,
        [
            "# general \u{b7} 1",
            "robin \u{b7} 1",
            "Direct message \u{b7} 1"
        ]
    );
}
