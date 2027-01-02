//! "Connected!" between a finished sign-in and the server's own page
//! (UI-263).

use owncord_client::types::{
    AttemptId, ConnectionState, DeltaGroup, DeltaKind, Rev, ServerPolicies, TerminalReason,
};
use owncord_testserver::pending_cert;

use super::*;

const FRAME: Duration = Duration::from_millis(16);

/// The server of `session` sends its channels and people.
fn send_ready(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) {
    let group = fixtures::ready(session(), 1);
    vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    vcx.run_until_parked();
}

/// The server is there, and the screen has said so.
pub(super) fn server_ready(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) {
    send_ready(models, vcx);
    vcx.executor().advance_clock(FRAME);
    vcx.run_until_parked();
}

fn route(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Route {
    vcx.read_entity(models, |m, cx| m.navigator.read(cx).main())
}

const SERVER: fn() -> Route = || Route::Server { session: session() };

/// Signed in, and the server has not sent its channels yet.
fn greeted(
    cx: &mut TestAppContext,
    fake: &Rc<Fake>,
) -> (Entity<ConnectView>, Entity<ViewModels>, VisualTestContext) {
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, models, mut vcx) = open(cx, Rc::clone(fake));
    sign_in_by_keyboard(&mut vcx);
    vcx.run_until_parked();
    assert_eq!(greets(&view, &mut vcx), Some(false));
    assert_eq!(route(&models, &mut vcx), Route::Connect);
    (view, models, vcx)
}

fn greets(view: &Entity<ConnectView>, vcx: &mut VisualTestContext) -> Option<bool> {
    vcx.read_entity(view, |v, _| v.greets())
}

/// The user went to `elsewhere`: the server gets ready in its tab and leaves
/// them there.
fn waits_in_its_tab(
    view: &Entity<ConnectView>,
    models: &Entity<ViewModels>,
    elsewhere: &Route,
    vcx: &mut VisualTestContext,
) {
    assert_eq!(greets(view, vcx), None);
    server_ready(models, vcx);
    wait(vcx, 30);
    assert_eq!(route(models, vcx), *elsewhere);
    assert_eq!(tabs(models, vcx), ["chat.example:8443"]);
}

/// The server takes the connection: it says who it is and its `motd`.
fn take_connection(models: &Entity<ViewModels>, motd: Option<&str>, vcx: &mut VisualTestContext) {
    let mut policies = ServerPolicies::default();
    policies.welcome = motd.map(Into::into);
    let policies = DeltaKind::PoliciesChanged {
        policies: policies.into(),
    };
    let group = DeltaGroup::new(session(), Rev(1), vec![policies]);
    let up = ConnectionState::Connected {
        attempt: AttemptId(1),
        restart_at: None,
    };
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| m.apply_group(group, cx));
        models.read(cx).servers.clone().update(cx, |s, cx| {
            s.set_state(session(), &up);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

/// Until the server took the connection the form goes on signing in: nothing
/// is pressed there and nothing sent.
#[gpui::test]
fn the_form_waits_until_the_server_takes_the_connection(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake::default());
    let (view, models, mut vcx) = greeted(cx, &fake);
    let says = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.says_connected());
    assert!(!says(&mut vcx));
    assert!(vcx.debug_bounds("connected").is_none());
    assert!(vcx.debug_bounds("connect-settings").is_some());
    let sent = calls(&fake);
    vcx.simulate_keystrokes("p w enter");
    click(&mut vcx, "sign-in");
    click(&mut vcx, "add-server");
    assert_eq!(calls(&fake), sent);
    assert_eq!(greets(&view, &mut vcx), Some(false));
    assert!(vcx.debug_bounds("dialog").is_none());

    take_connection(&models, None, &mut vcx);
    assert!(says(&mut vcx));
    assert!(vcx.debug_bounds("connected").is_some());
}

/// The message of the day has a line of its own, and none without one.
#[gpui::test]
fn the_message_of_the_day_is_shown(cx: &mut TestAppContext) {
    for (motd, shown) in [(Some("Welcome!"), true), (None, false)] {
        let (_, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
        take_connection(&models, motd, &mut vcx);
        assert!(vcx.debug_bounds("connected").is_some());
        let line = vcx.debug_bounds("connected-motd");
        assert_eq!(line.is_some(), shown);
    }
}

/// The page takes the place of the form, says "Ready!" for a frame and gives
/// way to the server.
#[gpui::test]
fn the_screen_says_connected_until_the_server_is_ready(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    take_connection(&models, None, &mut vcx);
    assert!(vcx.debug_bounds("connected").is_some());
    assert!(vcx.debug_bounds("connect-settings").is_none());
    wait(&mut vcx, 5);
    assert_eq!(route(&models, &mut vcx), Route::Connect);

    send_ready(&models, &mut vcx);
    assert_eq!(greets(&view, &mut vcx), Some(true));
    assert_eq!(route(&models, &mut vcx), Route::Connect);
    vcx.executor().advance_clock(FRAME);
    vcx.run_until_parked();
    assert_eq!(greets(&view, &mut vcx), None);
    assert_eq!(route(&models, &mut vcx), SERVER());
}

/// A server that never sends its channels is shown as it is after a while.
#[gpui::test]
fn a_server_that_sends_nothing_opens_after_a_while(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    wait(&mut vcx, 29);
    assert_eq!(route(&models, &mut vcx), Route::Connect);
    wait(&mut vcx, 1);
    assert_eq!(route(&models, &mut vcx), SERVER());
    assert_eq!(greets(&view, &mut vcx), None);
}

/// Edge case: the session ends, asks about a certificate or loses its
/// connection before the server sent anything. Its page says what is wrong,
/// so it opens at once.
#[gpui::test]
fn a_session_with_something_to_say_shows_it(cx: &mut TestAppContext) {
    for news in [
        ConnectionState::Terminal(TerminalReason::SessionReplaced),
        ConnectionState::Paused(pending_cert("chat.example:8443", "AA:BB", None)),
        ConnectionState::Reconnecting {
            failures: 1,
            retry_at: std::time::Instant::now() + Duration::from_secs(4),
            why: None,
            can_retry_now: false,
        },
    ] {
        let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
        vcx.update(|_, cx| {
            models.read(cx).servers.clone().update(cx, |s, cx| {
                s.set_state(session(), &news);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        assert_eq!(route(&models, &mut vcx), SERVER(), "{news:?}");
        assert_eq!(greets(&view, &mut vcx), None, "{news:?}");
    }
}

/// A name the server gives itself meanwhile is taken over; on a stream one
/// that goes by its address is covered.
#[gpui::test]
fn the_screen_has_the_name_of_the_server(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    let name = |vcx: &mut VisualTestContext| {
        let name = vcx.read_entity(&view, |v, cx| v.greeted_name(cx));
        name.to_string()
    };
    assert_eq!(name(&mut vcx), "chat.example:8443");
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    assert!(!name(&mut vcx).contains("chat"));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            assert!(s.rename("chat.example:8443", "Friends"));
            cx.notify();
        });
    });
    assert_eq!(name(&mut vcx), "Friends");
}

/// Edge case: the user wants something else from this screen meanwhile, say
/// with an invite. That is done, and the server waits in its tab.
#[gpui::test]
fn a_new_wish_takes_the_screen(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    go_to(&models, &mut vcx, OnConnect::AddServer);
    waits_in_its_tab(&view, &models, &Route::Connect, &mut vcx);
}

/// Edge case: a sign-in the user left for another one works after all. It
/// waits in its tab, and the newer one keeps the screen and the active tab.
#[gpui::test]
fn a_late_sign_in_leaves_the_newer_one_alone(cx: &mut TestAppContext) {
    let fake = Rc::new(Fake {
        sign_in_delay: Duration::from_secs(5),
        ..Fake::default()
    });
    let work = remembered("work", "Work", "bob", false);
    fake.servers.borrow_mut().push(work);
    fake.replies
        .borrow_mut()
        .extend([signed_in_to("old", 9).unwrap(), Ok(connected())]);
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    sign_in_by_keyboard(&mut vcx);
    click(&mut vcx, "server-work");
    vcx.run_until_parked();
    assert_eq!(
        calls(&fake).last().map(String::as_str),
        Some("come_back work 7")
    );
    assert_eq!(greets(&view, &mut vcx), Some(false));
    wait(&mut vcx, 5);
    assert_eq!(tabs(&models, &mut vcx).len(), 2);
    assert_eq!(greets(&view, &mut vcx), Some(false));
    let active = vcx.read_entity(&models, |m, cx| m.servers.read(cx).active()?.session);
    assert_eq!(active, Some(session()));
    server_ready(&models, &mut vcx);
    assert_eq!(route(&models, &mut vcx), SERVER());
}

/// Edge case: the user opens another page while the server gets ready. It
/// waits in its tab and does not pull them back.
#[gpui::test]
fn a_user_who_went_elsewhere_stays_there(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    let other = SessionId::new(8).unwrap();
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_server(other);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let other = Route::Server { session: other };
    waits_in_its_tab(&view, &models, &other, &mut vcx);
}

/// A server of the launch that comes up meanwhile does not take the screen,
/// also when nobody touched it yet, as after a link that signs in.
#[gpui::test]
fn a_server_of_the_launch_waits_behind(cx: &mut TestAppContext) {
    let fake = launching(&["work"], [("work", 5, signed_in_to("work", 2))]);
    let mut home = saved("home", "Home", "alice");
    home.accounts = vec![owncord_client::types::UserId::new(7).unwrap()];
    fake.servers.borrow_mut().push(home);
    fake.replies.borrow_mut().push_back(Ok(connected()));
    let (view, models, mut vcx) = open(cx, Rc::clone(&fake));
    let home = ComeBack {
        server: "home".into(),
        user: None,
    };
    go_to(&models, &mut vcx, OnConnect::SignIn(home));
    assert_eq!(greets(&view, &mut vcx), Some(false));
    wait(&mut vcx, 6);
    assert_eq!(route(&models, &mut vcx), Route::Connect);
    server_ready(&models, &mut vcx);
    assert_eq!(route(&models, &mut vcx), SERVER());
}

/// The window closes meanwhile: the next one shows the server.
#[gpui::test]
fn a_closed_window_opens_on_the_server(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    drop(view);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    let route = vcx.cx.read(|cx| models.read(cx).navigator.read(cx).main());
    assert_eq!(route, SERVER());
}

/// The channel open last time was deleted since: the server opens, not a
/// channel that is gone.
#[gpui::test]
fn a_last_channel_that_is_gone_is_not_opened(cx: &mut TestAppContext) {
    let there = ChannelId::new(3).unwrap();
    for (channel, kept) in [(there, true), (ChannelId::new(999).unwrap(), false)] {
        let fake = Rc::new(Fake::default());
        let BackendStep::Connected(mut info) = connected() else {
            panic!("connected() signs in");
        };
        info.last_channel = Some(channel);
        (fake.replies.borrow_mut()).push_back(Ok(BackendStep::Connected(info)));
        let (_, models, mut vcx) = open(cx, Rc::clone(&fake));
        sign_in_by_keyboard(&mut vcx);
        server_ready(&models, &mut vcx);
        let shown = route(&models, &mut vcx);
        assert_eq!(shown != SERVER(), kept, "{shown:?}");
    }
}
