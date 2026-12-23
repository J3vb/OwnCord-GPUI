//! The update bar, the About page and what shows once after an update
//! (UI-130, UI-131).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::sync::Arc;

use common::fake_updates::Host;
use common::*;
use feat_settings::{UpdateBar, WhatsNew, release_notes};
use gpui::{App, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::SettingsStore;
use owncord_client::settings::{SettingValue, registry};
use owncord_client::updater::{Offer, Package, UpdateError, Verdict, Version};
use owncord_services::updates::{Updates, init_updates};
use owncord_viewmodel::{SettingsTab, TimeZone, ViewModels, fixtures};

const PAGE: &str = "https://github.com/J3vb/OwnCord-GPUI/releases/tag/v1.1.0";

fn offer(package: bool) -> Offer {
    Offer {
        version: Version::new(1, 1, 0),
        notes_url: PAGE.into(),
        required: false,
        package: package.then(|| Package {
            url: String::new(),
            size: 84_000_000,
            sha256: String::new(),
        }),
        until: 0,
    }
}

fn updates(cx: &mut App) -> (Rc<Host>, Entity<Updates>) {
    let host = Rc::new(Host::default());
    let updates = init_updates(host.clone(), cx);
    (host, updates)
}

fn found(
    host: &Host,
    updates: &Entity<Updates>,
    verdict: Result<Verdict, UpdateError>,
    vcx: &mut VisualTestContext,
) {
    host.checks.borrow_mut().push_back(verdict);
    vcx.update(|_, cx| updates.update(cx, Updates::check_now));
    vcx.run_until_parked();
}

fn shows(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// One view over the whole window.
struct Over(gpui::AnyView);

impl Render for Over {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.0.clone())
    }
}

#[gpui::test]
fn the_bar_offers_downloads_and_can_be_closed(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let a = all.clone();
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(400.)), move |_, cx| {
            let bar = UpdateBar::new(a, cx);
            cx.new(|_| Over(bar.into()))
        });
    assert!(!shows(&mut vcx, "update-bar"), "nothing to offer");
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    assert!(shows(&mut vcx, "update-bar"));
    click(&mut vcx, "update-see-new");
    assert_eq!(vcx.opened_url().as_deref(), Some(PAGE));
    click(&mut vcx, "update-later");
    assert!(!shows(&mut vcx, "update-bar"));

    // One that fails says so, and the same bar tries again.
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    host.fails.set(Some(UpdateError::Network));
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, "update-later"), "it can be dismissed");
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, "update-bar"));
    assert!(!shows(&mut vcx, "update-now"), "it downloads");

    // This install is updated another way: only its page opens.
    let (host, all) = vcx.update(|_, cx| updates(cx));
    let bar = all.clone();
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(400.)), move |_, cx| {
            let bar = UpdateBar::new(bar, cx);
            cx.new(|_| Over(bar.into()))
        });
    found(&host, &all, Ok(Verdict::Offer(offer(false))), &mut vcx);
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, "update-later"), "nothing downloads");
}

#[gpui::test]
fn the_about_page_asks_offers_and_says_what_waits(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(shows(&mut vcx, "about-version"));
    assert!(!shows(&mut vcx, "about-check-updates"), "cannot ask");
    open_tab(&mut vcx, &models, SettingsTab::Logs);

    let (host, all) = vcx.update(|_, cx| updates(cx));
    open_tab(&mut vcx, &models, SettingsTab::About);
    host.checks
        .borrow_mut()
        .push_back(Ok(Verdict::Offer(offer(true))));
    click(&mut vcx, "about-check-updates");
    assert!(shows(&mut vcx, "about-update"));
    click(&mut vcx, "about-update-now");
    assert!(vcx.update(|_, cx| all.read(cx).progress().busy()));

    let (host, all) = vcx.update(|_, cx| updates(cx));
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    open_tab(&mut vcx, &models, SettingsTab::About);
    let waits = Verdict::WaitsForServers {
        offer: offer(true),
        servers: vec!["Home".into(), "Club".into()],
    };
    found(&host, &all, Ok(waits), &mut vcx);
    assert!(shows(&mut vcx, "about-update-waits"));
    assert!(!shows(&mut vcx, "about-update"));
    found(&host, &all, Err(UpdateError::Expired), &mut vcx);
    assert!(shows(&mut vcx, "about-update-overdue"));

    click(&mut vcx, "settings-update_checks-off");
    assert!(!fake.store.bool(registry::UPDATE_CHECKS));
}

const NOTES: &str = "## v1.1.0\n\nNew things.\n\n### Added\n- One\n\n## v1.0.0\n\nFirst.\n";

/// The app started as `version` on a store that saw `seen` before.
fn started(
    cx: &mut TestAppContext,
    store: &Arc<SettingsStore>,
    version: &'static str,
) -> (Entity<ViewModels>, VisualTestContext) {
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m
    });
    let (m, store) = (models.clone(), Arc::clone(store));
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(700.)), move |_, cx| {
            let notes = release_notes::parse(NOTES);
            let view = WhatsNew::start(version, notes, store, m, cx);
            cx.new(|_| Over(view.into()))
        });
    vcx.run_until_parked();
    (models, vcx)
}

#[gpui::test]
fn the_notes_show_once_after_an_update_then_the_card(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    let (_, mut vcx) = started(cx, &store, "1.0.0");
    assert!(!shows(&mut vcx, "whats-new"), "a fresh install");
    assert!(!shows(&mut vcx, "feedback-card"));

    let (_, mut vcx) = started(cx, &store, "1.1.0");
    assert!(shows(&mut vcx, "whats-new"));
    assert!(!shows(&mut vcx, "feedback-card"), "one after the other");
    click(&mut vcx, "whats-new-close");
    assert!(!shows(&mut vcx, "whats-new"));
    click(&mut vcx, "feedback-close");
    assert!(!shows(&mut vcx, "feedback-card"));

    let (_, mut vcx) = started(cx, &store, "1.1.0");
    assert!(!shows(&mut vcx, "whats-new"), "the same version again");
    // The next update asks for no feedback again, and has no notes here.
    let (_, mut vcx) = started(cx, &store, "1.2.0");
    assert!(!shows(&mut vcx, "whats-new"));
    assert!(!shows(&mut vcx, "feedback-card"));
}

/// Edge case: the way to the history leaves the card for the next start.
#[gpui::test]
fn the_history_opens_about_and_the_card_waits(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    let old = SettingValue::Text(Arc::from("1.0.0"));
    store.set(registry::SEEN_VERSION, old).unwrap();
    let (models, mut vcx) = started(cx, &store, "1.1.0");
    click(&mut vcx, "whats-new-history");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.close_settings();
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(!shows(&mut vcx, "feedback-card"));
    let (_, mut vcx) = started(cx, &store, "1.1.0");
    assert!(shows(&mut vcx, "feedback-card"));
}
