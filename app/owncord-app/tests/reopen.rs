//! The window closes to the tray and opens again: messages that came
//! meanwhile are not read before they show.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;

use gpui::{AppContext as _, Empty, TestAppContext, px, size};
use owncord_app::window::shell::AppShell;
use owncord_client::types::SessionId;
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{RouteKind, TimeZone, ViewModels, fixtures};

#[gpui::test]
fn a_window_from_the_tray_reads_nothing_before_it_shows(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let session = SessionId::new(1).unwrap();
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session, 12, cx);
        m
    });
    let navigator = models.read_with(cx, |m, _| m.navigator.clone());
    let mut registry = DestinationRegistry::new();
    registry.register(RouteKind::Connect, |_, cx| cx.new(|_| Empty).into());
    let chat = Rc::new(common::Chat::default());
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (root, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    let read = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|_, cx| navigator.read(cx).visible_panes().main_at_bottom)
    };
    assert!(read(&mut vcx), "a short channel is read by opening it");

    drop(root);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    // As the next window does first (Windows): it has the focus before any
    // view of it is there.
    cx.update(|cx| {
        navigator.update(cx, |n, _| n.set_window_focused(true));
        assert!(!navigator.read(cx).visible_panes().main_at_bottom);
    });
}
