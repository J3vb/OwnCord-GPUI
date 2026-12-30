//! The layout at each window size.

use super::*;

fn check_layout(cx: &mut TestAppContext, w: f32, h: f32) {
    let (_, _, mut vcx) = open(cx, size(px(w), px(h)));
    vcx.run_until_parked();
    let wide = w >= 1280.;
    let narrow = w < 900.;
    let (w, h) = (px(w), px(h));
    let gap = px(6.);
    let top = bounds(&mut vcx, "top-bar");
    let main = bounds(&mut vcx, "main-pane");
    let user = bounds(&mut vcx, "user-bar");
    let composer = bounds(&mut vcx, "composer");

    // The top bar across the window, 36 px high, with the 32 px row of the
    // server tabs under it unless the window is too small for one.
    let high = if w <= px(640.) { 36. } else { 68. };
    assert_eq!(
        (top.origin.y, top.size.width, top.size.height),
        (px(0.), w, px(high))
    );
    // Sidebar | main | members, each a panel with 6 px gaps; below 1280 px
    // the member list leaves the layout, below 900 px the sidebar too
    // (UI-10).
    if narrow {
        assert!(vcx.debug_bounds("sidebar").is_none());
        bounds(&mut vcx, "sidebar-menu");
        assert_eq!(main.origin.x, gap);
        assert_eq!(
            bounds(&mut vcx, "search").size.width,
            px(28.),
            "search is an icon"
        );
    } else {
        let sidebar = bounds(&mut vcx, "sidebar");
        let voice = bounds(&mut vcx, "voice-panel-slot");
        assert_eq!((sidebar.origin.x, sidebar.size.width), (gap, px(260.)));
        assert_eq!(sidebar.origin.y, top.bottom() + gap);
        assert_eq!(main.origin.x, sidebar.right() + gap);
        assert_eq!(main.size.height, sidebar.size.height);
        // The voice panel slot is the bottom of the sidebar.
        assert!(voice.bottom() <= sidebar.bottom() && voice.origin.y >= sidebar.origin.y);
        assert!(vcx.debug_bounds("sidebar-menu").is_none());
    }
    if wide {
        let members = bounds(&mut vcx, "member-list");
        assert_eq!(members.origin.x, main.right() + gap);
        assert_eq!((members.right(), members.size.width), (w - gap, px(240.)));
    } else {
        assert!(vcx.debug_bounds("member-list").is_none());
        assert_eq!(main.right(), w - gap);
    }
    assert!(main.size.width > px(300.), "main pane keeps room: {main:?}");
    // The composer sits at the bottom of the main pane.
    assert!(main.contains(&composer.origin) && composer.bottom() <= main.bottom());
    // Bottom bar: the user bar at the left.
    assert_eq!((user.origin.x, user.bottom()), (gap, h));
    assert!(user.size.width <= px(300.));
    assert!(user.origin.y >= main.bottom());
    // The Direct button sits to the right of the user bar (UI-12).
    let direct = bounds(&mut vcx, "direct-button");
    assert!(direct.origin.x >= user.right() && direct.bottom() <= h);
}

#[gpui::test]
fn layout_at_1920_by_1080(cx: &mut TestAppContext) {
    check_layout(cx, 1920., 1080.);
}

#[gpui::test]
fn layout_at_1280_by_720(cx: &mut TestAppContext) {
    check_layout(cx, 1280., 720.);
}

#[gpui::test]
fn layout_at_940_by_600(cx: &mut TestAppContext) {
    check_layout(cx, 940., 600.);
}

#[gpui::test]
fn layout_at_640_by_480(cx: &mut TestAppContext) {
    check_layout(cx, 640., 480.);
}

/// UI-10: in folded layouts the member toggle opens the list over the
/// chat, the menu button opens the channels, and Escape closes either;
/// picking a channel closes the channel overlay.
#[gpui::test]
fn folded_panels_open_as_overlays(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(640.), px(480.)));
    let menu = bounds(&mut vcx, "sidebar-menu");
    vcx.simulate_click(menu.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let overlay = bounds(&mut vcx, "sidebar-overlay");
    let main = bounds(&mut vcx, "main-pane");
    assert!(main.contains(&overlay.center()), "drawn over the chat");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("sidebar-overlay").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));

    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    let members = bounds(&mut vcx, "member-overlay");
    assert_eq!(members.right(), px(640. - 6.));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_none());

    // Widening with the list open docks it.
    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    vcx.simulate_resize(size(px(1400.), px(800.)));
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_none());
    bounds(&mut vcx, "member-list");
}

/// A large server draws only the member rows in view, and scrolling draws
/// the next ones.
#[gpui::test]
fn a_large_member_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    vcx.update(|_, cx| fixtures::crowd(&models, session(), 2000, 0, cx));
    vcx.run_until_parked();
    // 2,000 members and their headers.
    let drawn = |vcx: &mut VisualTestContext| -> Vec<usize> {
        (0..2010)
            .filter(|n| {
                let name = Box::leak(format!("member-slot-{n}").into_boxed_str());
                vcx.debug_bounds(name).is_some()
            })
            .collect()
    };
    let first = drawn(&mut vcx);
    assert!(first.first() == Some(&0) && first.len() < 40, "{first:?}");

    let at = bounds(&mut vcx, "member-rows").center();
    // The second step is over rows that were never built.
    for by in [-300., -2100.] {
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(by))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    let later = drawn(&mut vcx);
    assert!(
        later.first() > first.last() && later.len() < 40,
        "{later:?}"
    );
}

#[gpui::test]
fn a_session_whose_channels_arrive_later_opens_its_first_channel(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    fixtures::shows(session());
    let models = cx.update(fixtures::models);
    cx.update(|cx| {
        let nav = models.read(cx).navigator.clone();
        nav.update(cx, |n, _| n.open_server(session()));
    });
    let m = models.clone();
    let (shell, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(Chat(Rc::default())), w, cx))
        });
    assert_eq!(vcx.read_entity(&shell, |s, _| s.open_channel()), None);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(fixtures::ready(session(), 3), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(
        vcx.read_entity(&shell, |s, _| s.open_channel()),
        Some(ch(fixtures::GENERAL))
    );
}

/// A message appended below the last row leaves no gap: the row that was
/// last keeps the height the list measured for it, and the space under the
/// newest row stays the list's bottom padding, above the typing line.
#[gpui::test]
fn an_appended_message_leaves_no_gap_above_it(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let typing = bounds(&mut vcx, "typing-line");
    let composer = bounds(&mut vcx, "composer");
    assert_eq!(typing.bottom(), composer.origin.y);
    let last = bounds(&mut vcx, "message-row-11");
    assert_eq!(last.bottom() + px(16.), typing.origin.y);

    let rows = fixtures::messages(fixtures::GENERAL, 13);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![rows[12].clone()],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let before = bounds(&mut vcx, "message-row-11");
    let newest = bounds(&mut vcx, "message-row-12");
    assert_eq!(before.bottom(), newest.origin.y, "no gap between the rows");
    assert_eq!(before.size.height, last.size.height);
    assert_eq!(newest.bottom() + px(16.), typing.origin.y);
}

/// A reply shows the quote of its original above its head, and a click on
/// a reaction chip adds the viewer's reaction (UI-26, UI-27).
#[gpui::test]
fn a_reply_quotes_its_original_and_a_chip_reacts(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, Reaction, ReactionAction, ReplyRef, ReplySnippet, Rev,
    };

    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("reply-line").is_none());
    let rows = fixtures::messages(fixtures::GENERAL, 13);
    let parent = rows[11].server_id().unwrap();
    let mut reply = (*rows[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: parent,
        snippet: Some(ReplySnippet::Live {
            author: None,
            author_name: Arc::from("CI"),
            byline: owncord_client::types::Byline::Webhook { avatar_id: None },
            avatar: None,
            text: Arc::clone(&rows[11].rich),
            has_attachments: false,
        }),
    }));
    reply.reactions = Arc::new([Reaction {
        emoji: Arc::from("\u{1F44D}"),
        count: 2,
        me: false,
    }]);
    let message = reply.server_id().unwrap();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::new(reply)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let (line, tag) = (
        bounds(&mut vcx, "reply-line"),
        bounds(&mut vcx, "author-tag"),
    );
    assert!(line.contains(&tag.center()), "BOT beside the quoted name");
    click(&mut vcx, "reply-line");
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), parent)]);
    click(&mut vcx, "reaction-chip-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(
            ch(fixtures::GENERAL),
            message,
            MessageAction::React {
                emoji: "\u{1F44D}".into(),
                action: ReactionAction::Add,
            },
        )]
    );
}

/// A folded list closes on a press in the chat, which still does what it does
/// there, and when another channel opens. A press in the list and its menu
/// leaves it open.
#[gpui::test]
fn folded_lists_close_when_the_chat_is_used(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(800.), px(600.)));
    let channels = |vcx: &mut VisualTestContext| vcx.debug_bounds("sidebar-overlay").is_some();
    click(&mut vcx, "sidebar-menu");
    let row = bounds(&mut vcx, "channel-3").center();
    let (right, none) = (gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_down(row, right, none);
    vcx.simulate_mouse_up(row, right, none);
    vcx.run_until_parked();
    assert!(channels(&mut vcx), "the menu of a row leaves the list open");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(channels(&mut vcx), "Escape closed the menu only");

    // The composer takes the focus and the list closes.
    vcx.update(|w, cx| w.blur(cx));
    let composer = bounds(&mut vcx, "composer");
    let beside = gpui::point(composer.right() - px(200.), composer.center().y);
    vcx.simulate_click(beside, none);
    vcx.run_until_parked();
    assert!(!channels(&mut vcx));
    assert!(vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx)));

    // Another channel by its key.
    click(&mut vcx, "sidebar-menu");
    assert!(channels(&mut vcx));
    vcx.dispatch_action(feat_chat::actions::NextChannel);
    vcx.run_until_parked();
    assert!(!channels(&mut vcx));

    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_some());
    vcx.dispatch_action(feat_chat::actions::NextChannel);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_none());
}

/// A list the user opened before the server's channels came stays open when
/// the first channel opens by itself.
#[gpui::test]
fn the_first_channel_leaves_a_folded_list_open(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(fixtures::models);
    cx.update(|cx| {
        let nav = models.read(cx).navigator.clone();
        nav.update(cx, |n, _| n.open_server(session()));
    });
    let m = models.clone();
    let (shell, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(Chat(Rc::default())), w, cx))
        });
    fixtures::shows(session());
    click(&mut vcx, "sidebar-menu");
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(fixtures::ready(session(), 3), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    bounds(&mut vcx, "sidebar-overlay");
}

/// Before a server sent its channels and members their places are grey rows
/// under its name (UI-07); while it cannot be reached the member list says so.
#[gpui::test]
fn lists_to_come_are_grey_rows(cx: &mut TestAppContext) {
    use owncord_client::types::{ConnectionState, DeltaGroup, DeltaKind, Rev};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown = |vcx: &mut VisualTestContext| {
        ["channel-skeleton", "member-skeleton", "member-list-empty"]
            .map(|name| vcx.debug_bounds(name).is_some())
    };
    assert_eq!(shown(&mut vcx), [false; 3]);

    let new = SessionId::new(100).unwrap();
    let nav = vcx.read_entity(&models, |m, _| m.navigator.clone());
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    vcx.update(|_, cx| {
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", new);
            s.activate(new);
            cx.notify();
        });
        nav.update(cx, |n, cx| {
            n.open_server(new);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [true, true, false]);
    bounds(&mut vcx, "server-root");

    // The channels it had last time, while the server does not answer.
    let state = ConnectionState::Reconnecting {
        failures: 1,
        retry_at: std::time::Instant::now() + std::time::Duration::from_secs(9),
        why: None,
        can_retry_now: true,
    };
    let channels = fixtures::channels();
    let kept = DeltaGroup::new(
        new,
        Rev(1),
        vec![DeltaKind::ChannelTreeChanged { channels }],
    );
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| m.apply_group(kept, cx));
        servers.update(cx, |s, cx| {
            s.set_state(new, &state);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), [false, false, true]);
}
