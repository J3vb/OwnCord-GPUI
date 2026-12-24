//! The first channel of a session, chosen while the server view is built,
//! reaches whoever follows the navigator: the client loads its history.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{AppContext as _, Empty, TestAppContext, px, size};
use owncord_app::window::shell::AppShell;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{RouteKind, TimeZone, ViewModels, fixtures};

#[gpui::test]
fn the_first_channel_is_published_when_the_tree_is_there_first(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session, 12, cx);
        // As during a sign-in: the sign-in screen, and no channel chosen.
        let navigator = m.read(cx).navigator.clone();
        navigator.update(cx, |n, _| {
            n.session_ended(session);
            n.show_connect();
        });
        m
    });
    let panes = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&panes);
    let navigator = models.read_with(cx, |m, _| m.navigator.clone());
    let _publish = cx.update(|cx| {
        cx.observe(&navigator, move |n, cx| {
            if let Some(p) = n.update(cx, |n, _| n.take_publish()) {
                seen.borrow_mut().push(p.main_channel);
            }
        })
    });
    let mut registry = DestinationRegistry::new();
    registry.register(RouteKind::Connect, |_, cx| cx.new(|_| Empty).into());
    let chat = Rc::new(common::Chat::default());
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    // Signed in: the tree is there before the server view is first built.
    vcx.update(|_, cx| {
        navigator.update(cx, |n, cx| {
            if n.open_server(session) {
                cx.notify();
            }
        });
    });
    vcx.run_until_parked();
    let last = panes.borrow().last().copied();
    assert_eq!(last, Some(ChannelId::new(1)));
}
