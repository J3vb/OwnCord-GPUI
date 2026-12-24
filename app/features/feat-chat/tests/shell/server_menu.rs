//! The + button after the server tabs with its join dialog (UI-47), and the
//! menu of a right click on a tab (UI-49).

use gpui::{Modifiers, MouseButton};
use owncord_client::SavedServer;
use owncord_viewmodel::{ComeBack, OnConnect, Route, SettingsTab};

use super::*;

fn saved(key: &str, name: &str) -> SavedServer {
    SavedServer {
        key: key.into(),
        address: format!("https://{key}"),
        name: name.into(),
        username: String::new(),
        last_connected: None,
        accounts: Vec::new(),
        remembered: None,
        session_only: false,
        auto_login: false,
        external_content: None,
        own_name: String::new(),
        icon: None,
        epoch: None,
    }
}

fn shown_key(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(models, |m, cx| {
        let servers = m.servers.read(cx);
        servers.entry(session()).unwrap().key.to_string()
    })
}

/// What the sign-in screen is asked to do, and the route.
fn wish(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> (Option<OnConnect>, Route) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let got = (n.take_on_connect(), n.main());
            n.open_server(session());
            cx.notify();
            got
        })
    })
}

/// Opens the + menu and presses Enter on its row `row`, from 1.
fn pick_in_add_menu(vcx: &mut VisualTestContext, row: usize) {
    click(vcx, "server-add");
    for _ in 0..row {
        vcx.simulate_keystrokes("down");
    }
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

/// The + menu lists the saved servers without a tab, and each row leads to
/// the sign-in screen with the current server still signed in.
#[gpui::test]
fn the_add_menu_opens_saved_servers_and_new_ones(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let shown = shown_key(&models, &mut vcx);
    sent.saved_servers
        .borrow_mut()
        .extend([saved(&shown, "Friends"), saved("home:8443", "Home")]);
    pick_in_add_menu(&mut vcx, 1);
    let to = ComeBack {
        server: "home:8443".into(),
        user: None,
    };
    assert_eq!(
        wish(&models, &mut vcx),
        (Some(OnConnect::SignIn(to)), Route::Connect),
        "the server that is open is not in the list"
    );
    pick_in_add_menu(&mut vcx, 2);
    assert_eq!(
        wish(&models, &mut vcx),
        (Some(OnConnect::AddServer), Route::Connect)
    );
    assert!(
        sent.server_calls.borrow().is_empty(),
        "nobody is signed out"
    );
}

/// The join dialog says when a text is no invite, and hands a link on.
#[gpui::test]
fn the_join_dialog_takes_an_invite_link(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(940.), px(600.)));
    pick_in_add_menu(&mut vcx, 2);
    bounds(&mut vcx, "join-dialog");
    vcx.simulate_input("not an invite");
    vcx.simulate_keystrokes("enter");
    bounds(&mut vcx, "join-error");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("owncord://invite/abc123?host=new.example");
    assert!(vcx.debug_bounds("join-error").is_none());
    click(&mut vcx, "join-confirm");
    let (to, route) = wish(&models, &mut vcx);
    let Some(OnConnect::Invite(invite)) = to else {
        panic!("{to:?}");
    };
    assert_eq!(invite.code.as_str(), "abc123");
    assert_eq!(route, Route::Connect);
    assert!(vcx.debug_bounds("join-dialog").is_none());
}

/// Opens the menu of tab `name` and presses Enter on its row `row`, from 1.
fn pick_in_tab_menu(vcx: &mut VisualTestContext, name: &'static str, row: usize) {
    let at = bounds(vcx, name).center();
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
    for _ in 0..row {
        vcx.simulate_keystrokes("down");
    }
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

/// The server's name over the channels shows who is online and opens its
/// menu; Mark as read is offered only while something is unread.
#[gpui::test]
fn the_server_name_opens_the_server_menu(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    bounds(&mut vcx, "server-online");
    let mut pick_first = |unread: bool| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_unread(session(), unread, 0);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        click(&mut vcx, "server-menu");
        vcx.simulate_keystrokes("down enter");
        vcx.run_until_parked();
        vcx.read_entity(&models, |m, cx| m.navigator.read(cx).settings())
    };
    assert_eq!(pick_first(true), None);
    let read = format!("read {}", session().get());
    assert_eq!(sent.server_calls.borrow().as_slice(), [read]);
    assert_eq!(pick_first(false), Some(SettingsTab::Notifications));
}

/// UI-79: the header over the channels has the icon beside the name and the
/// online count; a long name is cut and moves nothing out of the header.
#[gpui::test]
fn the_server_header_keeps_its_icon_beside_a_long_name(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let icon = bounds(&mut vcx, "server-icon");
    let online = bounds(&mut vcx, "server-online");
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            let key = s.active().unwrap().key.to_string();
            s.signed_in(&key, &"A rather long server name ".repeat(6), session());
            s.activate(session());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let header = bounds(&mut vcx, "server-menu");
    assert_eq!(bounds(&mut vcx, "server-icon"), icon);
    assert_eq!(bounds(&mut vcx, "server-online").origin, online.origin);
    assert!(
        icon.right() <= online.left(),
        "the icon stands before the text"
    );
    assert!(header.contains(&icon.origin) && header.contains(&icon.bottom_right()));
    let chevron = bounds(&mut vcx, "server-menu-chevron");
    assert!(chevron.right() <= header.right() && chevron.left() >= online.right());
}

/// A server that goes by its address: its tab, the header over its channels
/// and what a menu says of it are covered while streaming.
#[gpui::test]
fn streamer_mode_covers_a_server_named_by_its_address(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    sent.saved_servers
        .borrow_mut()
        .push(saved("club.example", ""));
    let said = |vcx: &mut VisualTestContext| {
        let items = vcx.update(|_, cx| ServerShell::add_menu(&shell, cx));
        let label = items[0].label().to_owned();
        (vcx.debug_bounds("server-name-cover").is_some(), label)
    };
    assert_eq!(said(&mut vcx), (false, "club.example".to_owned()));
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    assert_eq!(said(&mut vcx), (true, "••••••••".to_owned()));

    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            let key = s.active().unwrap().key.to_string();
            s.rename(&key, "Friends");
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(!said(&mut vcx).0);
}

/// A right click on a tab acts on that tab's server, shown or not; Log out
/// and Remove ask first.
#[gpui::test]
fn the_tab_menu_acts_on_its_own_server(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let other = SessionId::new(100).unwrap();
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", other);
            s.activate(session());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    sent.saved_servers
        .borrow_mut()
        .push(saved("club:8443", "Book club"));
    let tab = "server-tab-1";
    pick_in_tab_menu(&mut vcx, tab, 1);
    pick_in_tab_menu(&mut vcx, tab, 2);
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("https://club:8443"));
    // The third row is the tab's place.
    pick_in_tab_menu(&mut vcx, tab, 4);
    assert_eq!(
        sent.server_calls.borrow().as_slice(),
        ["read 100", "close 100"]
    );

    pick_in_tab_menu(&mut vcx, tab, 5);
    assert!(sent.log_outs.borrow().is_empty(), "asks first");
    click(&mut vcx, "log-out-confirm");
    assert_eq!(sent.log_outs.borrow().as_slice(), [other]);

    // The server goes away under the question: the dialog goes with it.
    pick_in_tab_menu(&mut vcx, tab, 6);
    bounds(&mut vcx, "remove-server-confirm");
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.session_ended(other);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("remove-server-confirm").is_none());
    assert_eq!(sent.server_calls.borrow().len(), 2);
    let active = vcx.read_entity(&shell, |s, cx| s.own_presence(cx).session);
    assert_eq!(active, Some(session()));
}
