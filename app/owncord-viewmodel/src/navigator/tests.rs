//! Tests of the navigator.

use super::*;

fn s(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}
fn c(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

#[test]
fn focus_and_bottom_are_readable() {
    let mut n = Navigator::new();
    assert!(!n.window_focused() && n.main_at_bottom());
    n.set_window_focused(true);
    n.set_main_at_bottom(false);
    assert!(n.window_focused() && !n.main_at_bottom());
}

/// The next window may have the focus before its views say what they
/// show: nothing counts as read until then.
#[test]
fn a_closed_window_reads_nothing_when_the_next_one_opens() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    n.set_window_focused(true);
    n.set_main_at_bottom(true);
    assert!(n.visible_panes().main_at_bottom);
    assert!(n.window_closed());
    assert!(!n.window_closed(), "nothing left to change");
    n.set_window_focused(true);
    assert!(!n.visible_panes().main_at_bottom);
}

#[test]
fn closing_a_server_drops_only_the_wish_for_it() {
    let mut n = Navigator::new();
    n.go_to_connect(OnConnect::AddServer);
    n.stay_away(s(1));
    assert_eq!(n.take_on_connect(), Some(OnConnect::AddServer));
    let to = ComeBack {
        server: "home".into(),
        user: None,
    };
    n.come_back_to(s(1), to);
    n.stay_away(s(1));
    n.session_ended(s(1));
    assert_eq!(n.take_on_connect(), None);
}

#[test]
fn panes_follow_the_main_route() {
    let mut n = Navigator::new();
    assert_eq!(n.visible_panes(), VisiblePanes::default());
    assert_eq!(n.take_publish(), Some(VisiblePanes::default()));
    assert_eq!(n.take_publish(), None, "unchanged panes are not published");

    assert!(n.open_channel(s(1), c(5)));
    assert!(!n.open_channel(s(1), c(5)));
    n.set_window_focused(true);
    let p = n.take_publish().unwrap();
    assert_eq!(p.session_id, Some(s(1)));
    assert_eq!(p.main_channel, Some(c(5)));
    assert!(p.window_focused && !p.main_at_bottom);
    assert_eq!(p.thread, None);

    // Its view says where it opened; scrolling is one publish.
    assert!(n.set_main_at_bottom(true));
    assert!(n.take_publish().unwrap().main_at_bottom);
    // Nothing of the next channel is read before its view says so.
    n.open_channel(s(1), c(6));
    let p = n.take_publish().unwrap();
    assert_eq!(p.main_channel, Some(c(6)));
    assert!(!p.main_at_bottom);
}

#[test]
fn connect_screen_and_toggles_publish_no_channel() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    n.toggle_direct();
    assert!(n.direct_open());
    // Panels do not change what core derives.
    let before = n.visible_panes();
    n.toggle_members();
    assert!(!n.members_open());
    assert_eq!(n.visible_panes(), before);
    assert!(n.show_connect());
    assert!(!n.direct_open());
    let p = n.visible_panes();
    assert_eq!(
        (p.session_id, p.main_channel, p.main_at_bottom),
        (None, None, false)
    );
    // Another session's channel drops the DM state of the first.
    n.open_channel(s(1), c(5));
    n.toggle_direct();
    n.open_channel(s(2), c(1));
    assert!(!n.direct_open());
}

#[test]
fn the_moderation_center_reads_nothing_and_closes_on_any_move() {
    let mut n = Navigator::new();
    assert!(!n.toggle_moderation(), "no server");
    n.open_channel(s(1), c(1));
    n.set_main_at_bottom(true);
    n.open_thread(c(9));
    assert!(n.toggle_moderation() && n.moderation_open());
    assert_eq!(n.thread_panel(), None);
    let seen = n.visible_panes();
    assert_eq!((seen.main_channel, seen.main_at_bottom), (None, false));
    assert_eq!(n.main_channel(), Some(c(1)), "to come back to");
    assert!(n.toggle_moderation(), "a second press closes it");
    assert_eq!(n.visible_panes().main_channel, Some(c(1)));
    for go in [
        |n: &mut Navigator| n.open_channel(s(1), c(1)),
        |n: &mut Navigator| n.open_channel(s(1), c(2)),
        |n: &mut Navigator| n.open_server(s(2)),
        |n: &mut Navigator| n.show_connect(),
    ] {
        n.open_channel(s(1), c(1));
        n.toggle_moderation();
        assert!(go(&mut n) && !n.moderation_open());
    }
    // A DM the center covers comes back instead of a popup of it.
    n.open_channel(s(1), c(1));
    n.toggle_moderation();
    assert!(n.open_dm_popup(c(1)) && !n.moderation_open());
    assert_eq!(n.open_dm(), None);
}

/// Edge case: the channel behind the center goes, or its call moves or
/// ends, while the user writes a note.
#[test]
fn the_moderation_center_stays_when_the_place_behind_it_changes() {
    for (go, after) in [
        (
            (|n| n.channel_removed(s(1), c(2), GonePlace::Channel, false))
                as fn(&mut Navigator) -> bool,
            None,
        ),
        (|n| n.move_call_view(s(1), c(3)), Some(c(3))),
        (Navigator::leave_call_view, Some(c(1))),
    ] {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(1));
        n.open_channel(s(1), c(2));
        n.toggle_moderation();
        assert!(go(&mut n) && n.moderation_open());
        assert_eq!(n.main_channel(), after);
        assert!(n.open_behind(s(1), c(4)) && n.moderation_open());
        let seen = n.visible_panes();
        assert_eq!((seen.main_channel, seen.main_at_bottom), (None, false));
        n.close_moderation();
        assert_eq!(n.visible_panes().main_channel, Some(c(4)));
    }
}

#[test]
fn a_popout_leaves_the_members_and_closes_with_its_channel() {
    let mut n = Navigator::new();
    assert!(!n.toggle_popout(Popout::Pins), "no channel open");
    n.open_channel(s(1), c(1));
    assert!(n.toggle_popout(Popout::Pins));
    assert_eq!(n.popout_channel(Popout::Pins), Some(c(1)));
    assert!(n.members_open(), "it floats over them");
    assert!(n.toggle_popout(Popout::Pins), "a second press closes it");
    assert_eq!(n.popout_channel(Popout::Pins), None);

    n.toggle_popout(Popout::Pins);
    n.open_channel(s(1), c(2));
    assert!(!n.close_popout(), "its channel was left");
}

#[test]
fn a_thread_stands_beside_the_members_and_closes_with_its_channel() {
    let mut n = Navigator::new();
    assert!(!n.open_thread(c(50)), "no channel open");
    n.open_channel(s(1), c(1));
    assert!(n.open_thread(c(50)));
    assert!(!n.open_thread(c(50)), "already open");
    assert_eq!(n.thread_panel(), Some(c(50)));
    assert_eq!(n.visible_panes().thread, Some(c(50)));
    assert!(n.members_open());
    n.toggle_members();
    assert_eq!(n.thread_panel(), Some(c(50)), "each has its own place");

    // A pop-out floats over the thread; opening a thread closes it.
    n.toggle_popout(Popout::Pins);
    assert_eq!(n.thread_panel(), Some(c(50)));
    assert!(n.open_thread(c(50)));
    assert_eq!(n.popout_channel(Popout::Pins), None);

    assert!(n.close_thread() && !n.close_thread());
    assert_eq!(n.visible_panes().thread, None);
    n.open_thread(c(50));
    n.open_channel(s(1), c(2));
    assert_eq!(n.thread_panel(), None);
    assert!(!n.members_open(), "as the user left it");
}

/// The call takes the width of the member list. The user can open it for the
/// moment; after the call it is as they left it.
#[test]
fn the_members_step_aside_for_the_call_and_come_back() {
    let mut n = Navigator::new();
    for kept in [true, false] {
        n.show_members(kept);
        assert!(n.set_members_aside(true));
        assert!(!n.set_members_aside(true), "they are aside");
        assert!(!n.members_open());
        n.toggle_members();
        assert!(n.members_open(), "for the moment");
        assert_eq!(n.members_wanted(), kept, "which is not kept");
        assert!(n.set_members_aside(false));
        assert_eq!(n.members_open(), kept);
    }
}

#[test]
fn a_server_without_a_channel_publishes_the_session_only() {
    let mut n = Navigator::new();
    assert_eq!(n.main().kind(), RouteKind::Connect);
    assert!(n.open_server(s(1)));
    assert!(!n.open_server(s(1)), "the same session is no change");
    assert_eq!(n.main().kind(), RouteKind::Server);
    let p = n.visible_panes();
    assert_eq!((p.session_id, p.main_channel), (Some(s(1)), None));
    assert!(!p.main_at_bottom, "no conversation, nothing to mark read");
    assert!(n.open_channel(s(1), c(3)));
    assert_eq!(n.main().kind(), RouteKind::Server);
    // Opening the server again does not drop the open channel.
    assert!(!n.open_server(s(1)));
    assert_eq!(n.main_channel(), Some(c(3)));
}

/// Edge case: a server switch keeps each server's tabs but closes the
/// popup, and a DM that leaves the list takes its tab and popup.
#[test]
fn dm_tabs_stay_per_server_and_a_gone_dm_closes_its_popup() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    n.observe_dms(s(1), &[(c(40), 0), (c(41), 0)]);
    n.toggle_direct();
    assert!(n.open_dm_popup(c(40)));
    assert!(!n.direct_open(), "a pick closes the Direct panel");
    assert_eq!((n.dm_tabs(), n.open_dm()), (&[c(40)][..], Some(c(40))));
    n.open_server(s(2));
    assert!(n.dm_tabs().is_empty() && n.open_dm().is_none());
    n.open_channel(s(1), c(5));
    assert_eq!(n.dm_tabs(), [c(40)], "the first server's tabs are back");
    assert_eq!(n.open_dm(), None);
    n.open_dm_popup(c(40));
    assert!(n.observe_dms(s(1), &[(c(41), 0)]));
    assert!(n.dm_tabs().is_empty() && n.open_dm().is_none());
    n.open_dm_popup(c(41));
    assert!(n.session_ended(s(1)));
    assert_eq!(n.main(), Route::Connect);
    n.open_channel(s(1), c(5));
    assert!(n.dm_tabs().is_empty(), "an ended session's tabs are gone");
}

/// Edge case: a DM that took a while to open. It shows where it was
/// asked for, and only gets a tab once the user is somewhere else.
#[test]
fn a_slow_dm_does_not_take_over_what_was_opened_meanwhile() {
    let start = |popup: Option<i64>| {
        let mut n = Navigator::new();
        n.open_channel(s(1), c(5));
        popup.map(|dm| n.open_dm_popup(c(dm)));
        let then = n.on_screen();
        (n, then)
    };
    let (mut n, then) = start(Some(41));
    n.minimise_dm();
    assert!(n.show_asked_dm(c(40), then));
    assert_eq!(n.open_dm(), Some(c(40)), "folding a popup is no move");

    let (mut n, then) = start(None);
    n.open_dm_popup(c(41));
    assert!(n.show_asked_dm(c(40), then));
    assert_eq!(n.open_dm(), Some(c(41)), "another DM");
    assert_eq!(n.dm_tabs(), [c(40), c(41)]);

    let (mut n, then) = start(None);
    n.open_channel(s(1), c(6));
    assert!(n.show_asked_dm(c(40), then));
    assert_eq!((n.main_channel(), n.open_dm()), (Some(c(6)), None));
    assert_eq!(n.dm_tabs(), [c(40)]);

    let (mut n, then) = start(None);
    n.open_thread(c(70));
    let in_thread = n.on_screen();
    assert!(n.show_asked_dm(c(40), then));
    assert_eq!((n.open_dm(), n.dm_tabs()), (None, &[c(40)][..]), "a thread");
    n.close_thread();
    n.show_asked_dm(c(40), in_thread);
    assert_eq!(n.open_dm(), Some(c(40)), "closing a thread is no move");
}

/// The answer to "open a DM" can come before the list that has it: an
/// unread count that changes in between leaves the popup open.
#[test]
fn a_popup_stays_until_its_dm_was_listed_and_left() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    for before in [&[][..], &[(c(41), 0)]] {
        n.observe_dms(s(1), before);
        n.open_dm_popup(c(40));
        n.observe_dms(s(1), before);
        assert_eq!(n.open_dm(), Some(c(40)), "{before:?}");
        n.observe_dms(s(1), &[(c(40), 0), (c(41), 0)]);
        assert_eq!(n.open_dm(), Some(c(40)));
        assert!(n.observe_dms(s(1), &[(c(41), 0)]));
        assert_eq!(n.open_dm(), None);
    }
}

#[test]
fn the_thread_panel_publishes_its_bottom() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    assert!(!n.visible_panes().thread_at_bottom, "no thread is open");
    n.open_thread(c(50));
    assert!(!n.visible_panes().thread_at_bottom, "not read by opening");
    assert!(n.set_thread_at_bottom(true) && !n.set_thread_at_bottom(true));
    assert!(n.visible_panes().thread_at_bottom);
    n.open_thread(c(51));
    assert!(
        !n.visible_panes().thread_at_bottom,
        "a new one waits for its view"
    );
}

/// Edge case: the popup is read only while it is open, at the bottom
/// and the window is focused (core reads `dm_at_bottom` with
/// `open_dm`); minimising keeps the tab, a hidden tab swaps in.
#[test]
fn popup_clicks_minimise_move_to_main_and_publish_its_bottom() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    n.set_window_focused(true);
    n.open_dm_popup(c(40));
    let p = n.visible_panes();
    assert_eq!((p.open_dm, p.dm_at_bottom), (Some(c(40)), false));
    assert!(n.set_dm_at_bottom(true));
    assert!(n.visible_panes().dm_at_bottom);
    assert!(n.click_dm_tab(c(40)), "clicking the shown tab minimises");
    let p = n.visible_panes();
    assert_eq!((p.open_dm, p.dm_at_bottom), (None, false));
    assert_eq!(n.dm_tabs(), [c(40)]);
    assert!(n.click_dm_tab(c(40)));
    assert!(
        !n.visible_panes().dm_at_bottom,
        "a reopened popup is read once its view says so"
    );
    assert!(!n.click_dm_tab(c(99)), "no tab, no popup");
    n.open_dm_popup(c(41));
    n.open_dm_popup(c(42));
    assert!(n.pick_hidden_dm_tab(c(40)));
    assert_eq!(n.dm_tabs(), [c(40), c(42), c(41)]);
    assert!(n.move_dm_to_main(c(40)));
    assert_eq!((n.main_channel(), n.open_dm()), (Some(c(40)), None));
    assert_eq!(n.dm_tabs()[0], c(40), "the tab stays");
    assert!(
        !n.click_dm_tab(c(40)),
        "a DM in the main pane gets no popup"
    );
    assert!(!n.open_dm_popup(c(40)));
    assert_eq!(n.open_dm(), None);
    n.open_dm_popup(c(41));
    n.open_channel(s(1), c(41));
    assert_eq!(
        n.open_dm(),
        None,
        "opening it in the main pane leaves the popup"
    );
    n.open_channel(s(1), c(5));
    n.open_dm_popup(c(42));
    assert!(n.close_dm_tabs(&[c(42), c(41)]));
    assert_eq!((n.dm_tabs(), n.open_dm()), (&[c(40)][..], None));
}

#[test]
fn the_settings_window_opens_moves_and_closes_with_the_session() {
    use crate::SettingsTab;
    let mut n = Navigator::new();
    assert!(n.open_server(SessionId::new(1).unwrap()));
    assert!(n.open_settings(SettingsTab::VoiceVideo));
    assert!(!n.open_settings(SettingsTab::VoiceVideo));
    assert!(n.open_settings(SettingsTab::About));
    assert_eq!(n.settings(), Some(SettingsTab::About));
    assert!(n.close_settings());
    assert!(!n.close_settings());
    assert!(n.reopen_settings());
    assert_eq!(n.settings(), Some(SettingsTab::About), "the last tab");
    assert!(!n.reopen_settings(), "open already");
    assert!(n.show_connect());
    assert_eq!(n.settings(), None);
}

/// Nothing behind the settings window counts as read; closing it
/// publishes the channel as read again.
#[test]
fn the_settings_window_stops_read_marks_until_it_closes() {
    use crate::SettingsTab;
    let mut n = Navigator::new();
    n.open_channel(s(1), c(5));
    n.set_window_focused(true);
    n.set_main_at_bottom(true);
    assert!(n.take_publish().unwrap().main_at_bottom);
    n.open_settings(SettingsTab::About);
    assert!(!n.take_publish().unwrap().main_at_bottom);
    n.close_settings();
    assert!(n.take_publish().unwrap().main_at_bottom);
}

#[test]
fn the_direct_panels_tab_is_remembered() {
    let mut n = Navigator::new();
    assert_eq!(n.direct_tab(), DirectTab::Chats);
    assert!(n.set_direct_tab(DirectTab::People));
    assert!(!n.set_direct_tab(DirectTab::People));
    assert_eq!(n.direct_tab(), DirectTab::People);
}

/// A call without a chat that ends while another server shows leaves
/// nothing to come back to.
#[test]
fn a_server_opens_where_the_user_was_before_a_call_that_ended() {
    let mut n = Navigator::new();
    n.open_channel(s(1), c(1));
    n.open_channel(s(1), c(10));
    n.open_server(s(2));
    n.call_ended_elsewhere(s(1), c(10));
    n.open_server(s(1));
    assert_eq!(n.main_channel(), Some(c(1)));

    let mut n = Navigator::new();
    n.open_channel(s(1), c(10));
    n.open_server(s(2));
    n.call_ended_elsewhere(s(1), c(10));
    n.open_server(s(1));
    assert_eq!(n.main_channel(), None);
}

/// A conversation shows in the main pane or the popup, on its own server
/// only, and not under the settings or the Moderation Center.
#[test]
fn a_covered_conversation_does_not_show() {
    let mut n = Navigator::new();
    assert!(!n.shows(s(1), c(5)));
    n.open_channel(s(1), c(5));
    n.open_dm_popup(c(40));
    assert!(n.shows(s(1), c(5)) && n.shows(s(1), c(40)));
    assert!(!n.shows(s(1), c(6)) && !n.shows(s(2), c(5)));
    n.open_settings(crate::SettingsTab::Account);
    assert!(!n.shows(s(1), c(5)) && !n.shows(s(1), c(40)));
    n.close_settings();
    n.toggle_moderation();
    assert!(!n.shows(s(1), c(5)) && n.shows(s(1), c(40)));
}
