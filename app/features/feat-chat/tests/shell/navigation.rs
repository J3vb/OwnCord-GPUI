//! Tabs, the jump list, unread counts, status and the offline banner.

use super::*;

/// UI-79: the tabs open the top bar, with nothing before them; in a narrow
/// window only the button for the folded channels is, and the tab still names
/// the server.
#[gpui::test]
fn the_server_tabs_come_first_in_the_top_bar(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let tabs = bounds(&mut vcx, "server-tabs");
    assert!(tabs.left() < px(20.), "{tabs:?}");
    let whole = bounds(&mut vcx, "server-tab-0").size.width;

    let (_, _, mut vcx) = open(cx, size(px(640.), px(480.)));
    let menu = bounds(&mut vcx, "sidebar-menu");
    let tab = bounds(&mut vcx, "server-tab-0");
    assert!(menu.right() <= tab.left() && tab.left() - menu.right() < px(20.));
    assert_eq!(tab.size.width, whole, "the narrow tab keeps the whole name");
    // The window buttons take 138 px of the bar on Windows and may be absent
    // here, so the room for them is part of the check.
    if cfg!(not(target_os = "windows")) {
        let room = bounds(&mut vcx, "server-tabs").size.width;
        assert!(room - px(138.) >= whole, "{room:?} leaves too little");
    }
}

/// UI-08: tabs that do not fit shrink to icons, then the rest go behind
/// `+N`; the active tab stays whole, and a click opens a server.
#[gpui::test]
fn server_tabs_fold_into_icons_and_a_more_menu(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    vcx.update(|_, cx| {
        servers.update(cx, |s, _| {
            for i in 0..12 {
                let session = SessionId::new(100 + i).unwrap();
                s.signed_in(
                    &format!("s{i}"),
                    &format!("A rather long server name {i}"),
                    session,
                );
            }
            s.activate(session());
        });
    });
    // The first frame measures the tab area, the second fits it.
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    let area = bounds(&mut vcx, "server-tabs");
    let more = bounds(&mut vcx, "server-tabs-more");
    assert!(
        more.right() <= area.right() + px(0.5),
        "{more:?} in {area:?}"
    );
    let active = bounds(&mut vcx, "server-tab-0");
    let icon = bounds(&mut vcx, "server-tab-1");
    assert!(icon.size.width < active.size.width, "the others are icons");

    vcx.simulate_click(icon.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let active = vcx.read_entity(&servers, |s, _| s.active().and_then(|e| e.session));
    assert_eq!(active, SessionId::new(100));
    let _ = shell;
}

/// UI-09: Ctrl+K focuses the search field; typing lists channels before
/// servers, Down picks the next, Enter opens it and the composer gets the
/// focus back.
#[gpui::test]
fn ctrl_k_jumps_to_a_channel(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    let labels: Vec<String> = vcx.read_entity(&shell, |s, cx| {
        s.jump_results(cx)
            .iter()
            .map(|r| r.label.to_string())
            .collect()
    });
    assert_eq!(labels, ["music", "games", "Game room", "chat.example:8443"]);
    bounds(&mut vcx, "jump-results");

    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.simulate_input("hi");
    let typed = vcx.read_entity(&shell, |s, cx| s.composer().value(cx));
    assert_eq!(typed.as_ref(), "hi");

    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zzz");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-results").is_none(),
        "Escape closes it"
    );
}

/// A group whose title names three of its five people is found by the last.
#[gpui::test]
fn ctrl_k_finds_a_group_by_everyone_in_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let group = fixtures::group(100, "", None, &[41, 42, 43, 44, 45], "hello");
    vcx.update(|_, cx| fixtures::set_dms(&models, session(), vec![group], cx));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("user45");
    vcx.run_until_parked();
    let found = vcx.read_entity(&shell, |s, cx| s.jump_results(cx).to_vec());
    let labels: Vec<_> = found.iter().map(|r| r.label.as_ref()).collect();
    assert_eq!(labels, ["user41, user42, user43 and 2 more"]);
}

/// Ctrl+K lists everything before the user types: what is unread first, then
/// channels by the sidebar's order with their category and the DMs, then the
/// other servers, each with its unread mark. A muted channel is marked for a mention only.
#[gpui::test]
fn ctrl_k_lists_every_place_with_its_marks(cx: &mut TestAppContext) {
    use feat_chat::views::search::{JumpItem, JumpTarget};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let other = SessionId::new(77).unwrap();
    vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(100, "ann", 2, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
        for (channel, unread, mentions) in [(2, 4, 0), (3, 4, 0), (4, 4, 2), (100, 1, 0)] {
            fixtures::set_unread(&models, session(), channel, unread, mentions, cx);
        }
        let m = models.read(cx);
        let (levels, servers) = (m.notify_levels.clone(), m.servers.clone());
        levels.update(cx, |l, cx| {
            l.mute("chat.example:8443", ch(3), None, cx);
            l.mute("chat.example:8443", ch(4), None, cx);
        });
        servers.update(cx, |s, _| s.signed_in("other.example", "Other", other));
    });
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    let list = |vcx: &mut VisualTestContext| -> Vec<_> {
        vcx.read_entity(&shell, |s, cx| s.jump_results(cx).to_vec())
    };
    let all = list(&mut vcx);
    let seen: Vec<_> = all
        .iter()
        .map(|i| {
            let detail = i.detail.as_ref().map_or("", |d| d.as_ref());
            (i.label.as_ref(), detail, i.unread, i.mentions)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("games", "Text Channels", true, 0),
            ("photos", "Text Channels", false, 2),
            ("ann", "", true, 0),
            ("general", "Text Channels", false, 0),
            ("music", "Text Channels", false, 0),
            ("Lounge", "Voice Channels", false, 0),
            ("Game room", "Voice Channels", false, 0),
            ("Other", "", false, 0),
        ]
    );
    bounds(&mut vcx, "jump-unread-0");
    assert!(vcx.debug_bounds("jump-unread-3").is_none());

    // The DM opens in the main pane, a voice channel is joined.
    vcx.simulate_input("ANN");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(100)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("lou");
    assert!(matches!(
        list(&mut vcx)[..],
        [JumpItem {
            target: JumpTarget::Channel(..),
            ..
        }]
    ));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.voice.borrow().last(),
        Some(&VoiceAsk::Join(session(), ch(10)))
    );
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(100)), "still there");

    // People by name, but for the one with a DM (user 2) and the user.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("o");
    let people: Vec<_> = list(&mut vcx)
        .into_iter()
        .filter_map(|i| match i.target {
            JumpTarget::Person(_, user) => Some((i.label.to_string(), user)),
            _ => None,
        })
        .collect();
    assert!(people.len() >= 2, "{people:?}");
    assert!(people.iter().all(|(_, u)| ![1, 2].contains(&u.get())));
    let (name, user) = people[0].clone();
    vcx.simulate_keystrokes("escape ctrl-k");
    vcx.simulate_input(&name);
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.message_asks.borrow().last(), Some(&(session(), user)));
}

/// Edge case: a message moves a DM up while the list is open. The list and
/// the pick stand still, and Enter opens the DM that is picked.
#[gpui::test]
fn a_message_does_not_move_the_picked_dm(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let set = |order: [i64; 2], vcx: &mut VisualTestContext| {
        let dm = |id| match id {
            100 => fixtures::dm(100, "zed one", 2, "hello"),
            _ => fixtures::dm(101, "zed two", 3, "hi"),
        };
        vcx.update(|_, cx| fixtures::set_dms(&models, session(), order.map(dm).to_vec(), cx));
        vcx.run_until_parked();
    };
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.read_entity(&shell, |s, cx| {
            let list = s.jump_results(cx);
            list.iter().map(|i| i.label.to_string()).collect()
        })
    };
    set([100, 101], &mut vcx);
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zed");
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    let before = labels(&mut vcx);
    assert_eq!(before.len(), 2);
    let picked = if before[1] == "zed one" { 100 } else { 101 };
    for order in [[101, 100], [100, 101]] {
        set(order, &mut vcx);
        assert_eq!(labels(&mut vcx), before);
    }
    set([101, 100], &mut vcx);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(picked)));

    // A DM that is gone opens nothing: the list shows what there is.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zed one");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let left = vec![fixtures::dm(101, "zed two", 3, "hi")];
        fixtures::set_dms(&models, session(), left, cx);
    });
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(labels(&mut vcx).is_empty());
}

/// Edge case: more places than fit. The arrow keys scroll the picked one
/// into view, and Up from the first goes round to the last.
#[gpui::test]
fn the_jump_list_scrolls_with_the_pick(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        let dms = (0..30)
            .map(|n| fixtures::dm(100 + n, &format!("ann{n}"), 2, "hello"))
            .collect();
        fixtures::set_dms(&models, session(), dms, cx);
    });
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-result-0");
    assert!(vcx.debug_bounds("jump-result-35").is_none());
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let popup = bounds(&mut vcx, "jump-results");
    let last = bounds(&mut vcx, "jump-result-35");
    assert!(last.bottom() <= popup.bottom());
    let field = bounds(&mut vcx, "search");
    assert!(popup.top() >= field.bottom(), "the field stays in view");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(129)));
}

/// UI-08 and UI-13: an unread counter reaches the server tab and the typing
/// line names who types.
#[gpui::test]
fn unread_counts_reach_the_tab_and_end_with_the_channel(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UnreadRow, UserId};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = UnreadRow::default();
    row.unread = 4;
    row.mentions = 2;
    let apply = |kinds: Vec<DeltaKind>, rev: u64, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
            });
        });
        vcx.run_until_parked();
    };
    let tab = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let m = models.read(cx);
            let e = m.servers.read(cx).active().cloned().unwrap();
            (e.unread, e.mentions)
        })
    };
    apply(
        vec![
            DeltaKind::UnreadChanged {
                channel: ch(2),
                unread: row,
            },
            DeltaKind::TypingChanged {
                channel: ch(fixtures::GENERAL),
                users: vec![UserId::new(1).unwrap(), UserId::new(99).unwrap()].into(),
            },
        ],
        2,
        &mut vcx,
    );
    assert_eq!(tab(&mut vcx), (true, 2));
    let typing = vcx.update(|_, cx| {
        let m = models.read(cx);
        m.activity
            .read(cx)
            .typing(session(), ch(fixtures::GENERAL))
            .len()
    });
    assert_eq!(typing, 2);
    let line = vcx.update(|_, cx| shell.read(cx).typing_text(cx));
    assert_eq!(line.as_deref(), Some("owl and Someone are typing…"));
    let _ = bounds(&mut vcx, "typing-line");
    let _ = bounds(&mut vcx, "member-list");
    // A channel that goes away takes its counters with it.
    apply(
        vec![DeltaKind::ChannelRemoved { channel: ch(2) }],
        3,
        &mut vcx,
    );
    assert_eq!(tab(&mut vcx), (false, 0));
}

/// UI-14: a click on the user bar's name opens the status menu; a status
/// goes out with the custom status left alone, Enter in the field sets the
/// custom status, and Escape closes the menu.
#[gpui::test]
fn the_status_menu_sets_a_status_and_a_custom_status(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UserId};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
    });
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let b = bounds(vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    click(&mut vcx, "user-identity");
    bounds(&mut vcx, "status-menu");
    click(&mut vcx, "status-dnd");
    assert!(
        vcx.debug_bounds("status-menu").is_none(),
        "closes on a pick"
    );
    assert_eq!(
        sent.statuses.borrow().as_slice(),
        &[PresenceChange {
            status: Some(UserStatus::Dnd),
            ..PresenceChange::default()
        }]
    );
    // The session puts the pick in the viewer's member row at once; the bar
    // reads it there.
    let row = owncord_client::types::PresenceRow::new(UserStatus::Dnd);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::PresenceChanged {
                        user: UserId::new(1).unwrap(),
                        presence: Arc::new(row),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| shell.read(cx).own_presence(cx).status);
    assert_eq!(shown, UserStatus::Dnd);

    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input("  heads down ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.statuses.borrow().last(),
        Some(&PresenceChange {
            custom_status: Some("heads down".to_owned()),
            ..PresenceChange::default()
        }),
        "a custom status keeps the chosen status"
    );
    assert!(vcx.debug_bounds("status-menu").is_none());

    click(&mut vcx, "user-identity");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("status-menu").is_none(),
        "Escape closes it"
    );
    assert_eq!(sent.statuses.borrow().len(), 2);
}

/// A lost connection shows the offline banner with Retry now; the press
/// reaches the client; the banner goes once the session is back.
#[gpui::test]
fn the_offline_banner_offers_retry_until_reconnected(cx: &mut TestAppContext) {
    use owncord_client::types::{AttemptId, ConnectionState};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let placeholder = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.composer().placeholder(cx).to_string())
    };
    let online = placeholder(&mut vcx);
    assert!(vcx.debug_bounds("offline-banner").is_none());
    let set = |vcx: &mut VisualTestContext, state: ConnectionState| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                if s.set_state(session(), &state) {
                    cx.notify();
                }
            });
        });
        vcx.run_until_parked();
    };
    set(
        &mut vcx,
        ConnectionState::Reconnecting {
            failures: 1,
            retry_at: std::time::Instant::now() + std::time::Duration::from_secs(30),
            why: None,
            can_retry_now: true,
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert_ne!(placeholder(&mut vcx), online);
    let retry = bounds(&mut vcx, "offline-retry-now");
    vcx.simulate_click(retry.center(), gpui::Modifiers::none());
    assert_eq!(sent.retries.borrow().as_slice(), [session()]);

    set(
        &mut vcx,
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_none());

    // A filter in front of the server blocks the app while the connection
    // is up (D-487).
    let filter = |vcx: &mut VisualTestContext, on| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                assert!(s.set_filtered(session(), on));
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    filter(&mut vcx, true);
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert_eq!(placeholder(&mut vcx), online, "sending still works");
    filter(&mut vcx, false);
    assert!(vcx.debug_bounds("offline-banner").is_none());

    // An announced restart is told, and everything still works.
    let at = std::time::Instant::now() + std::time::Duration::from_secs(5);
    set(
        &mut vcx,
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: Some(at),
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert!(vcx.debug_bounds("offline-retry-now").is_none());
    assert_eq!(placeholder(&mut vcx), online);
}
