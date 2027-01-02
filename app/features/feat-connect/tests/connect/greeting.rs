//! "Connected!" between a finished sign-in and the server's own page
//! (UI-260).

use owncord_client::types::{ConnectionState, TerminalReason};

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

/// The page takes the place of the form, says "Ready!" for a frame and gives
/// way to the server.
#[gpui::test]
fn the_screen_says_connected_until_the_server_is_ready(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    assert!(vcx.debug_bounds("connected").is_some());
    assert!(vcx.debug_bounds("connect-panel").is_none());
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

/// Edge case: the session ends before the server sent anything. Its page
/// says why, so it opens at once.
#[gpui::test]
fn a_session_that_ends_meanwhile_shows_why(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, cx| {
            let ended = ConnectionState::Terminal(TerminalReason::SessionReplaced);
            s.set_state(session(), &ended);
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert_eq!(route(&models, &mut vcx), SERVER());
    assert_eq!(greets(&view, &mut vcx), None);
}

/// Edge case: the user opens another page while the server gets ready. It
/// waits in its tab and does not pull them back.
#[gpui::test]
fn a_user_who_went_elsewhere_stays_there(cx: &mut TestAppContext) {
    let (view, models, mut vcx) = greeted(cx, &Rc::new(Fake::default()));
    let other = SessionId::new(8).unwrap();
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    navigator.update(&mut vcx, |n, cx| {
        n.open_server(other);
        cx.notify();
    });
    vcx.run_until_parked();
    assert_eq!(greets(&view, &mut vcx), None);
    server_ready(&models, &mut vcx);
    wait(&mut vcx, 30);
    assert_eq!(
        route(&models, &mut vcx),
        Route::Server { session: other },
        "the server waits in its tab"
    );
    let held = vcx.read_entity(&models, |m, cx| {
        m.servers.read(cx).entry(session()).is_some()
    });
    assert!(held);
}

/// A server of the launch that comes up meanwhile does not take the screen.
#[gpui::test]
fn a_server_of_the_launch_waits_behind(cx: &mut TestAppContext) {
    let fake = launching(&["work"], [("work", 5, signed_in_to("work", 2))]);
    let (_, models, mut vcx) = greeted(cx, &fake);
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
