//! Server shell interaction: the keyboard path (composer, Alt+Up/Down
//! channel navigation) and the option-D layout at three window sizes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use feat_chat::{ChatActions, SendRejected, ServerShell};
use gpui::{
    App, AppContext as _, Bounds, Entity, Pixels, Size, TestAppContext, VisualTestContext, px, size,
};
use owncord_client::types::{ChannelId, SessionId, UserStatus, WindowKey};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

#[derive(Default)]
struct Sent(
    RefCell<Vec<(SessionId, ChannelId, String)>>,
    Cell<Option<SendRejected>>,
    /// Paging asks, in order: ("older" | "newer" | "release", channel).
    RefCell<Vec<(&'static str, ChannelId)>>,
    /// Status changes, in order.
    RefCell<Vec<(Option<UserStatus>, Option<String>)>>,
    /// Retry now presses, by session.
    RefCell<Vec<SessionId>>,
);

struct Chat(Rc<Sent>);

impl ChatActions for Chat {
    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        _: &mut App,
    ) -> Result<(), SendRejected> {
        if let Some(rejected) = self.0.1.get() {
            return Err(rejected);
        }
        self.0.0.borrow_mut().push((session, channel, text));
        Ok(())
    }
    fn load_older(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("older", w.0));
    }
    fn load_newer(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("newer", w.0));
    }
    fn release_history(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("release", w.0));
    }
    fn set_presence(
        &self,
        _: SessionId,
        status: Option<UserStatus>,
        custom: Option<String>,
        _: UserStatus,
        _: &mut App,
    ) {
        self.0.3.borrow_mut().push((status, custom));
    }
    fn retry_now(&self, session: SessionId, _: &mut App) {
        self.0.4.borrow_mut().push(session);
    }
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn open(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
) -> (Entity<ServerShell>, Rc<Sent>, VisualTestContext) {
    let (shell, sent, vcx, _) = open_with_models(cx, window);
    (shell, sent, vcx)
}

fn open_with_models(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
) -> (
    Entity<ServerShell>,
    Rc<Sent>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m
    });
    let sent = Rc::new(Sent::default());
    let chat = Chat(Rc::clone(&sent));
    let m = models.clone();
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    (shell, sent, vcx, models)
}

/// A message the client did not queue (full command queue) stays in the
/// composer, and goes out with the next Enter once the queue has room.
#[gpui::test]
fn a_rejected_send_keeps_the_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.1.set(Some(SendRejected::Busy));
    vcx.simulate_input("你好 world");
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "你好 world");

    sent.1.set(None);
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "你好 world".to_owned())]
    );
}

fn open_channel(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<ChannelId> {
    vcx.read_entity(shell, |s, _| s.open_channel())
}

#[gpui::test]
fn the_keyboard_path_sends_and_moves_between_channels(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // A fresh session opens its first text channel with the composer focused.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));

    vcx.simulate_input("hello there");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "hello there".to_owned())]
    );
    let empty = vcx.update(|_, cx| shell.read(cx).composer().value(cx).is_empty());
    assert!(empty, "the composer clears after sending");
    // An empty composer sends nothing.
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().len(), 1);

    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.simulate_keystrokes("alt-up alt-up");
    // Before the first text channel comes the last one; voice is skipped.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(4)));

    // Focus follows the channel: typing goes to the new composer.
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().last().map(|s| s.1), Some(ch(4)));
}

fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"))
}

fn check_layout(cx: &mut TestAppContext, w: f32, h: f32) {
    let (_, _, mut vcx) = open(cx, size(px(w), px(h)));
    vcx.run_until_parked();
    let wide = w >= 1280.;
    let narrow = w < 900.;
    let (w, h) = (px(w), px(h));
    let gap = px(8.);
    let top = bounds(&mut vcx, "top-bar");
    let main = bounds(&mut vcx, "main-pane");
    let user = bounds(&mut vcx, "user-bar");
    let direct = bounds(&mut vcx, "direct");
    let composer = bounds(&mut vcx, "composer");

    // One top bar across the window, 40 px high.
    assert_eq!(
        (top.origin.y, top.size.width, top.size.height),
        (px(0.), w, px(40.))
    );
    // Sidebar | main | members, each a card with 8 px gaps; below 1280 px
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
        assert_eq!((sidebar.origin.x, sidebar.size.width), (gap, px(240.)));
        assert_eq!(sidebar.origin.y, top.bottom());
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
    // Bottom bar: the user bar at the left, Direct at the far right.
    assert_eq!((user.origin.x, user.size.width), (gap, px(240.)));
    assert_eq!(user.bottom(), h - gap);
    assert!(user.origin.y >= main.bottom());
    assert_eq!(direct.right(), w - gap);
    assert_eq!(direct.bottom(), h - gap);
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
    assert_eq!(members.right(), px(640. - 8.));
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

#[gpui::test]
fn a_session_whose_channels_arrive_later_opens_its_first_channel(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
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

/// The open channel is removed: the shell opens the first text channel.
#[gpui::test]
fn a_removed_open_channel_opens_the_first_one(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::ChannelRemoved { channel: ch(2) }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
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
            .into_iter()
            .map(|r| r.label.to_string())
            .collect()
    });
    assert_eq!(labels, ["music", "games", "chat.example:8443"]);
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
    assert_eq!(line.as_deref(), Some("owl and Someone are typing..."));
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
    use owncord_client::types::UserId;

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
    assert_eq!(sent.3.borrow().as_slice(), &[(Some(UserStatus::Dnd), None)]);
    // The bar shows the pick at once, before any echo.
    let shown = vcx.update(|_, cx| shell.read(cx).own_presence(cx).status);
    assert_eq!(shown, UserStatus::Dnd);

    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input("  heads down ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.3.borrow().last(),
        Some(&(None, Some("heads down".to_owned()))),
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
    assert_eq!(sent.3.borrow().len(), 2);
}

/// A lost connection shows the offline banner with Retry now; the press
/// reaches the client; the banner goes once the session is back.
#[gpui::test]
fn the_offline_banner_offers_retry_until_reconnected(cx: &mut TestAppContext) {
    use owncord_client::types::{AttemptId, ConnectionState};
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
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
            can_retry_now: true,
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_some());
    let retry = bounds(&mut vcx, "offline-retry-now");
    vcx.simulate_click(retry.center(), gpui::Modifiers::none());
    assert_eq!(sent.4.borrow().as_slice(), [session()]);

    set(
        &mut vcx,
        ConnectionState::Connected {
            attempt: AttemptId(2),
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_none());
}
