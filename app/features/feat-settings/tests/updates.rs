//! The update button, the card of the first start, the About page and what shows once after an update
//! (UI-130, UI-131).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use common::fake_updates::Host;
use common::*;
use feat_settings::{FirstStart, UpdateButton, WhatsNew, release_notes};
use gpui::{App, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use gpui::{
    AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size,
};
use owncord_client::SettingsStore;
use owncord_client::last_run::{Ending, LastRun};
use owncord_client::settings::{SettingValue, registry};
use owncord_client::support::ReportParts;
use owncord_client::updater::{Offer, Package, ServerEpoch, UpdateError, Verdict, Version};
use owncord_services::updates::{Progress, Updates, init_updates};
use owncord_services::{SupportDesk, init_support};
use owncord_viewmodel::{SettingsTab, ViewModels, fixtures};

const PAGE: &str = "https://github.com/J3vb/OwnCord-GPUI/releases/tag/v1.1.0";

fn offer(package: bool) -> Offer {
    Offer {
        version: Version::new(1, 1, 0),
        notes_url: PAGE.into(),
        notes: String::new(),
        required: false,
        package: package.then(|| Package {
            url: String::new(),
            size: 84_000_000,
            sha256: String::new(),
        }),
        until: 0,
        strangers: Vec::new(),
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

/// The update button where the top bar has it.
struct InBar(Entity<UpdateButton>);

impl Render for InBar {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().flex().justify_end().child(self.0.clone()))
    }
}

impl Render for Over {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.0.clone())
    }
}

/// The update button at the right of a window's top.
fn button(cx: &mut TestAppContext, updates: Entity<Updates>) -> VisualTestContext {
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(400.)), move |_, cx| {
            let button = UpdateButton::new(updates, cx);
            cx.new(|_| InBar(button))
        });
    vcx
}

#[gpui::test]
fn the_button_stays_and_opens_a_card(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let mut vcx = button(cx, all.clone());
    assert!(!shows(&mut vcx, "update-button"), "nothing to offer");
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    assert!(shows(&mut vcx, "update-button"));
    assert!(!shows(&mut vcx, "update-card"), "it opens by a click");
    click(&mut vcx, "update-button");
    let card = vcx.debug_bounds("update-card").unwrap();
    assert!(card.right() <= px(900.), "{card:?}");
    click(&mut vcx, "update-see-new");
    assert_eq!(vcx.opened_url().as_deref(), Some(PAGE));

    // Every way to close it leaves the button.
    click(&mut vcx, "update-later");
    assert!(!shows(&mut vcx, "update-card"));
    click(&mut vcx, "update-button");
    click(&mut vcx, "update-button");
    assert!(!shows(&mut vcx, "update-card"), "the button closes it too");
    click(&mut vcx, "update-button");
    // More often than the card has buttons: Tab stays inside.
    vcx.simulate_keystrokes("tab tab tab tab tab escape");
    assert!(!shows(&mut vcx, "update-card"));
    click(&mut vcx, "update-button");
    vcx.simulate_click(point(px(20.), px(380.)), Modifiers::none());
    vcx.run_until_parked();
    assert!(!shows(&mut vcx, "update-card"));
    assert!(shows(&mut vcx, "update-button"));
}

/// The link in the card is a stop for Tab, before the card's buttons.
#[gpui::test]
fn the_card_link_opens_from_the_keyboard(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let mut vcx = button(cx, all.clone());
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    click(&mut vcx, "update-button");
    common::press(&mut vcx, "tab");
    common::press(&mut vcx, "enter");
    assert_eq!(vcx.opened_url().as_deref(), Some(PAGE));
}

/// Edge case: a saved server does not work with the version yet. The card
/// says so before the user takes it, and not once it is on its way.
#[gpui::test]
fn the_card_warns_of_a_server_left_behind(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let mut vcx = button(cx, all.clone());
    let mut leaves = offer(true);
    leaves.strangers = vec![stranger("Old club")];
    found(&host, &all, Ok(Verdict::Offer(leaves)), &mut vcx);
    click(&mut vcx, "update-button");
    assert!(shows(&mut vcx, "update-strangers"));
    click(&mut vcx, "update-now");
    assert!(vcx.update(|_, cx| all.read(cx).progress().busy()));
    assert!(!shows(&mut vcx, "update-strangers"));
}

/// Edge cases: a download that fails while the card is closed waits in it,
/// and an install that is updated another way only opens the page.
#[gpui::test]
fn the_card_downloads_and_says_what_went_wrong(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let mut vcx = button(cx, all.clone());
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    host.fails.set(Some(UpdateError::Network));
    vcx.update(|_, cx| all.update(cx, Updates::update_now));
    vcx.run_until_parked();
    click(&mut vcx, "update-button");
    let failed = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| matches!(all.read(cx).progress(), Progress::Failed(_)))
    };
    assert!(failed(&mut vcx));
    click(&mut vcx, "update-later");
    assert!(!failed(&mut vcx), "seen");
    click(&mut vcx, "update-button");
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, "update-card"));
    assert!(!shows(&mut vcx, "update-now"), "it downloads");
    // The version is gone: so is the card, and the next one starts closed.
    let (host, all) = vcx.update(|_, cx| updates(cx));
    let mut vcx = button(cx, all.clone());
    found(&host, &all, Ok(Verdict::Offer(offer(false))), &mut vcx);
    click(&mut vcx, "update-button");
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, "update-later"), "nothing downloads");
    found(&host, &all, Ok(Verdict::UpToDate), &mut vcx);
    assert!(!shows(&mut vcx, "update-button"));
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    assert!(!shows(&mut vcx, "update-card"));
}

/// An offer that got too old is asked for again, and a check that fails says
/// so in the card.
#[gpui::test]
fn the_card_says_that_a_check_failed(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let (host, all) = cx.update(updates);
    let mut vcx = button(cx, all.clone());
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    host.fails.set(Some(UpdateError::Expired));
    vcx.update(|_, cx| all.update(cx, Updates::update_now));
    vcx.run_until_parked();
    click(&mut vcx, "update-button");
    let said = "update-detail Couldn't check for updates. Try again later.";
    assert!(!shows(&mut vcx, said));
    host.checks
        .borrow_mut()
        .push_back(Err(UpdateError::Network));
    click(&mut vcx, "update-now");
    assert!(shows(&mut vcx, said));
    click(&mut vcx, "update-now");
    assert!(shows(
        &mut vcx,
        "update-detail Checking for updates\u{2026}"
    ));
}

#[gpui::test]
fn the_first_start_says_once_that_it_will_look(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    let models = cx.update(fixtures::models);
    let saved = Rc::new(Cell::new(false));
    let open = |cx: &mut TestAppContext| {
        let (s, m, saved) = (Arc::clone(&store), models.clone(), Rc::clone(&saved));
        let (_, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(900.), px(400.)), move |_, cx| {
                let card = FirstStart::new(s, m, move || !saved.get(), cx);
                cx.new(|_| Over(card.into()))
            });
        vcx
    };
    saved.set(true);
    assert!(!shows(&mut open(cx), "first-start"), "servers from before");
    saved.set(false);
    let mut vcx = open(cx);
    assert!(shows(&mut vcx, "first-start"));
    click(&mut vcx, "first-start-off");
    assert!(!store.bool(registry::UPDATE_CHECKS));
    assert!(!shows(&mut vcx, "first-start"));
    assert!(!shows(&mut open(cx), "first-start"), "the next start");

    for key in [registry::UPDATE_CHECKS, registry::UPDATE_NOTICE] {
        store.reset(key).unwrap();
    }
    let mut vcx = open(cx);
    click(&mut vcx, "first-start-ok");
    assert!(store.bool(registry::UPDATE_CHECKS));
    assert!(!shows(&mut vcx, "first-start"));
}

/// In a narrow window it leaves the corner, where it would cover the form,
/// and is a part of the page the sign-in screen draws.
#[gpui::test]
fn a_narrow_window_has_the_first_start_on_the_page(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    let models = cx.update(fixtures::models);
    for (width, over, on_page) in [(800., true, false), (799., false, true)] {
        let open = |cx: &mut TestAppContext, page: bool| {
            let (s, m) = (Arc::clone(&store), models.clone());
            let window = size(px(width), px(400.));
            let (_, _, vcx) = owncord_ui::testing::open_window(cx, window, move |_, cx| {
                let corner = FirstStart::new(s, m, || true, cx).into();
                let below = owncord_ui::sign_in::below_form(cx).expect("given to the form");
                cx.new(|_| Over(if page { below } else { corner }))
            });
            vcx
        };
        assert_eq!(shows(&mut open(cx, false), "first-start"), over, "{width}");
        let mut vcx = open(cx, true);
        assert_eq!(shows(&mut vcx, "first-start"), on_page, "{width}");
        if on_page {
            click(&mut vcx, "first-start-ok");
            assert!(store.bool(registry::UPDATE_NOTICE));
        }
    }
}

#[gpui::test]
fn the_about_page_asks_and_offers(cx: &mut TestAppContext) {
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
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    assert!(!shows(&mut vcx, "update-strangers"));
    let mut leaves = offer(true);
    leaves.strangers = (0..100).map(|n| stranger(&format!("Server {n}"))).collect();
    found(&host, &all, Ok(Verdict::Offer(leaves)), &mut vcx);
    assert!(shows(&mut vcx, "about-update"));
    let warning = vcx.debug_bounds("update-strangers").unwrap();
    assert!(warning.size.height < px(200.), "{warning:?}");
    found(&host, &all, Err(UpdateError::Expired), &mut vcx);
    assert!(shows(&mut vcx, "about-update-overdue"));

    click(&mut vcx, "settings-update_checks-off");
    assert!(!fake.store.bool(registry::UPDATE_CHECKS));
}

/// The offer shows its own notes, in a part of the page that scrolls; one
/// from before offers had them leads to its page.
#[gpui::test]
fn the_offer_shows_what_is_coming(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    let (host, all) = vcx.update(|_, cx| updates(cx));
    open_tab(&mut vcx, &models, SettingsTab::About);
    found(&host, &all, Ok(Verdict::Offer(offer(true))), &mut vcx);
    click(&mut vcx, "about-coming-missing");
    assert_eq!(vcx.opened_url().as_deref(), Some(PAGE));

    let mut told = offer(true);
    told.notes = "### Added\n".to_owned() + &"- One new thing\n".repeat(100);
    found(&host, &all, Ok(Verdict::Offer(told)), &mut vcx);
    assert!(!shows(&mut vcx, "about-coming-missing"));
    let page = vcx.debug_bounds("settings-page").unwrap();
    let notes = vcx.debug_bounds("about-coming-notes").unwrap();
    assert!(notes.right() <= page.right(), "{notes:?} in {page:?}");
    assert_eq!(notes.size.height, px(260.));
}

/// The notes of the running version wrap inside the page, as wide as they are.
#[gpui::test]
fn the_notes_of_this_version_stay_inside_the_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    let first = release_notes::bundled().remove(0);
    *fake.version.borrow_mut() = first.version.into();
    open_tab(&mut vcx, &models, SettingsTab::About);
    let page = vcx.debug_bounds("settings-page").unwrap();
    let notes = vcx.debug_bounds("about-notes").unwrap();
    assert!(notes.right() <= page.right(), "{notes:?} in {page:?}");
}

fn stranger(name: &str) -> ServerEpoch {
    ServerEpoch {
        key: name.to_lowercase(),
        name: name.into(),
        epoch: None,
        last_used: None,
    }
}

const NOTES: &str = "## v1.1.0\n\nNew things.\n\n### Added\n- One\n\n## v1.0.0\n\nFirst.\n";

/// The app started as `version` on a store that saw `seen` before.
fn started(
    cx: &mut TestAppContext,
    store: &Arc<SettingsStore>,
    version: &'static str,
) -> (Entity<ViewModels>, VisualTestContext) {
    started_on(cx, store, version, true)
}

/// The same, on a server or on the sign-in screen.
fn started_on(
    cx: &mut TestAppContext,
    store: &Arc<SettingsStore>,
    version: &'static str,
    server: bool,
) -> (Entity<ViewModels>, VisualTestContext) {
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        if server {
            fixtures::load(&m, session(), 12, cx);
        }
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

/// Edge case: the app starts on the sign-in screen and is closed there. The
/// notes are not lost: they wait for a start that reaches a server.
#[gpui::test]
fn the_notes_wait_until_somebody_sees_them(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    let old = SettingValue::Text(Arc::from("1.0.0"));
    store.set(registry::SEEN_VERSION, old).unwrap();
    let (_, mut vcx) = started_on(cx, &store, "1.1.0", false);
    assert!(!shows(&mut vcx, "whats-new"));
    let (_, mut vcx) = started(cx, &store, "1.1.0");
    assert!(shows(&mut vcx, "whats-new"));
    let (_, mut vcx) = started(cx, &store, "1.1.0");
    assert!(!shows(&mut vcx, "whats-new"), "seen");
}

/// The cards in the corner take turns: how the last run ended comes first.
#[gpui::test]
fn one_card_at_a_time_shows_in_the_corner(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let store = Arc::new(SettingsStore::new());
    for (key, value) in [
        (registry::SEEN_VERSION, "1.2.0"),
        (registry::FEEDBACK, "due"),
    ] {
        let value = SettingValue::Text(Arc::from(value));
        store.set(key, value).unwrap();
    }
    let desk = cx.update(|cx| {
        init_support(Rc::new(|_| ReportParts::default()), None, cx);
        SupportDesk::get(cx).unwrap()
    });
    let crashed = LastRun {
        version: "1.0.0".into(),
        started_ms: 1_797_942_000_000,
        seen_ms: 1_797_942_131_204,
        memory_mib: None,
        ending: Ending::Crashed,
        found: Vec::new(),
    };
    desk.update(cx, |d, cx| d.found(crashed, cx));

    let (_, mut feedback) = started(cx, &store, "1.2.0");
    assert!(!shows(&mut feedback, "feedback-card"));
    let models = cx.update(fixtures::models);
    let (_, _, mut first) =
        owncord_ui::testing::open_window(cx, size(px(900.), px(700.)), move |_, cx| {
            let card = FirstStart::new(store, models, || true, cx);
            cx.new(|_| Over(card.into()))
        });
    assert!(!shows(&mut first, "first-start"));

    desk.update(cx, |d, cx| d.dismiss(cx));
    cx.run_until_parked();
    assert!(shows(&mut feedback, "feedback-card"));
    assert!(shows(&mut first, "first-start"));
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
