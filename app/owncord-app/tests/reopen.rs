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

use gpui::{AppContext as _, Empty, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_app::window::shell::AppShell;
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{DraftKey, RouteKind, TimeZone, ViewModels, fixtures};

fn main_window(
    cx: &mut TestAppContext,
    models: &Entity<ViewModels>,
) -> (Entity<AppShell>, VisualTestContext) {
    let mut registry = DestinationRegistry::new();
    registry.register(RouteKind::Connect, |_, cx| cx.new(|_| Empty).into());
    let chat = Rc::new(common::Chat::default());
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (root, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    (root, vcx)
}

fn models(cx: &mut TestAppContext) -> Entity<ViewModels> {
    owncord_ui::testing::init(cx);
    cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, SessionId::new(1).unwrap(), 12, cx);
        m
    })
}

/// Nothing of the app holds on to the closed window's dialogs: a poll that
/// is written waits for the next window (D-521).
#[gpui::test]
fn a_poll_that_is_written_is_there_after_the_tray(cx: &mut TestAppContext) {
    let models = models(cx);
    let (root, mut vcx) = main_window(cx, &models);
    let plus = vcx.debug_bounds("plus").unwrap().center();
    vcx.simulate_click(plus, gpui::Modifiers::none());
    vcx.simulate_keystrokes("down enter");
    vcx.simulate_input("Lunch?");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("create-poll").is_some());
    drop(root);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    let at = DraftKey {
        session: SessionId::new(1).unwrap(),
        channel: ChannelId::new(fixtures::GENERAL).unwrap(),
    };
    let kept = cx.update(|cx| {
        let drafts = models.read(cx).drafts.clone();
        drafts.update(cx, |d, _| d.take_poll(at))
    });
    assert_eq!(kept.unwrap().draft.question, "Lunch?");
}

#[gpui::test]
fn a_window_from_the_tray_reads_nothing_before_it_shows(cx: &mut TestAppContext) {
    let models = models(cx);
    let navigator = models.read_with(cx, |m, _| m.navigator.clone());
    let (root, mut vcx) = main_window(cx, &models);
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
