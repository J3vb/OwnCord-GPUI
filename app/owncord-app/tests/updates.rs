//! When the app may ask for newer versions by itself (UI-134).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use gpui::{App, AppContext as _, Task, TestAppContext};
use owncord_client::ProfileStore;
use owncord_client::settings::{SettingValue, SettingsStore, registry};
use owncord_client::updater::{Offer, UpdateError, Verdict};
use owncord_services::updates::{Ready, UpdateHost};
use owncord_viewmodel::{TimeZone, ViewModels};

#[derive(Default)]
struct Host(Cell<u32>);

impl UpdateHost for Host {
    fn check(&self, asked: bool, _: &mut App) -> Task<Result<Verdict, UpdateError>> {
        assert!(!asked);
        self.0.set(self.0.get() + 1);
        Task::ready(Ok(Verdict::UpToDate))
    }

    fn download(
        &self,
        _: Offer,
        _: Arc<AtomicU64>,
        _: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>> {
        Task::ready(Err(UpdateError::Network))
    }

    fn may_quit(&self, _: &mut App) -> bool {
        true
    }

    fn restart(&self, _: &mut App) {}
}

/// Nothing is asked before the first server is saved, and nothing while the
/// switch is off.
#[gpui::test]
fn it_asks_only_after_the_first_sign_in_and_while_the_switch_is_on(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let host = Rc::new(Host::default());
    let profiles = Arc::new(ProfileStore::new(None));
    let store = Arc::new(SettingsStore::new());
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let kept = cx.update(|cx| {
        owncord_app::actions::updates::start_with(
            host.clone(),
            Arc::clone(&profiles),
            Arc::clone(&store),
            &models,
            cx,
        )
    });
    let wait = |cx: &mut TestAppContext| {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        host.0.get()
    };
    assert_eq!(wait(cx), 0, "a first start");

    profiles.add("Home", "chat.example").unwrap();
    cx.update(|cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |_, cx| cx.notify());
    });
    assert_eq!(wait(cx), 1);

    let set = |on| {
        store
            .set(registry::UPDATE_CHECKS, SettingValue::Bool(on))
            .unwrap()
    };
    set(false);
    wait(cx);
    cx.executor()
        .advance_clock(Duration::from_secs(9 * 60 * 60));
    assert_eq!(wait(cx), 1, "off");
    set(true);
    assert_eq!(wait(cx), 2);
    drop(kept);
}
