//! The settings window (UI-15): opening, tabs, search, Escape, device
//! picks and Log out.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use feat_settings::{SettingsActions, SettingsWindow};
use gpui::{
    App, AppContext as _, Bounds, Entity, Pixels, SharedString, Task, TestAppContext,
    VisualTestContext, px, size,
};
use owncord_client::settings::registry;
use owncord_client::types::{DeviceId, DeviceInfo, DeviceKind, SessionId, UserId};
use owncord_client::{SettingValue, SettingsStore};
use owncord_viewmodel::{SettingsTab, TimeZone, ViewModels, fixtures};

struct Fake {
    store: Arc<SettingsStore>,
    log_outs: RefCell<Vec<SessionId>>,
}

struct Actions(Rc<Fake>);

impl SettingsActions for Actions {
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.0.store)
    }
    fn audio_devices(&self, _: &mut App) -> Task<Vec<DeviceInfo>> {
        let device = |id: &str, name: &str, kind| DeviceInfo {
            id: DeviceId(Arc::from(id)),
            name: Arc::from(name),
            kind,
            is_default: false,
        };
        Task::ready(vec![
            device("mic-1", "Desk mic", DeviceKind::AudioInput),
            device("out-1", "Headset", DeviceKind::AudioOutput),
        ])
    }
    fn log_out(&self, session: SessionId, _: &mut App) {
        self.0.log_outs.borrow_mut().push(session);
    }
    fn version(&self) -> SharedString {
        "9.9.9".into()
    }
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<SettingsWindow>,
    Rc<Fake>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    owncord_ui::testing::init(cx);
    cx.update(feat_settings::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
        m
    });
    let fake = Rc::new(Fake {
        store: Arc::new(SettingsStore::new()),
        log_outs: RefCell::default(),
    });
    let (m, actions) = (models.clone(), Rc::clone(&fake));
    let (view, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(800.)), move |w, cx| {
            cx.new(|cx| SettingsWindow::new(m, Rc::new(Actions(actions)), w, cx))
        });
    vcx.run_until_parked();
    (view, fake, vcx, models)
}

fn open_tab(vcx: &mut VisualTestContext, models: &Entity<ViewModels>, tab: SettingsTab) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_settings(tab);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"))
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let b = bounds(vcx, name);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn open_now(vcx: &mut VisualTestContext, models: &Entity<ViewModels>) -> Option<SettingsTab> {
    vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings())
}

#[gpui::test]
fn the_window_opens_on_a_built_page_and_escape_closes_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    assert!(vcx.debug_bounds("settings-window").is_none(), "closed");

    // The user bar opens the nav's first tab; it is not built yet, so the
    // first built page shows and is the one marked.
    open_tab(&mut vcx, &models, SettingsTab::ALL[0]);
    let w = bounds(&mut vcx, "settings-window");
    assert!((f32::from(w.size.width) - (1280. - 2. * 115.2)).abs() < 1.);
    bounds(&mut vcx, "settings-theme-gunmetal");
    assert!(
        vcx.debug_bounds("settings-tab-account").is_none(),
        "no dead tab"
    );

    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
    assert!(vcx.debug_bounds("settings-theme-gunmetal").is_none());

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None);
    assert!(vcx.debug_bounds("settings-window").is_none());

    open_tab(&mut vcx, &models, SettingsTab::About);
    click(&mut vcx, "settings-close");
    assert_eq!(open_now(&mut vcx, &models), None);
}

#[gpui::test]
fn the_search_keeps_matching_tabs_only(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let shown = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).visible_tabs(cx));
    assert_eq!(shown(&mut vcx).len(), feat_settings::pages::BUILT.len());

    click(&mut vcx, "settings-search");
    vcx.simulate_input("headphones");
    vcx.run_until_parked();
    assert_eq!(shown(&mut vcx), vec![SettingsTab::VoiceVideo]);
    assert!(vcx.debug_bounds("settings-tab-about").is_none());

    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input("zzz");
    vcx.run_until_parked();
    assert!(shown(&mut vcx).is_empty());
    bounds(&mut vcx, "settings-no-match");
}

#[gpui::test]
fn a_device_pick_is_saved_and_a_missing_device_says_so(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::VoiceVideo);
    let label = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| view.read(cx).device_label(DeviceKind::AudioInput, cx))
    };
    assert_eq!(label(&mut vcx), "System default");

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.pick_device(DeviceKind::AudioInput, "mic-1", cx)
        });
    });
    assert_eq!(
        fake.store.get(registry::INPUT_DEVICE),
        Some(SettingValue::Text(Arc::from("mic-1")))
    );
    assert_eq!(label(&mut vcx), "Desk mic");

    // A device that was unplugged keeps its pick and says so.
    fake.store
        .set(
            registry::INPUT_DEVICE,
            SettingValue::Text(Arc::from("gone")),
        )
        .unwrap();
    assert_eq!(label(&mut vcx), "gone (not connected)");

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| v.pick_device(DeviceKind::AudioInput, "", cx));
    });
    assert_eq!(label(&mut vcx), "System default");
}

#[gpui::test]
fn log_out_asks_first_and_cancel_keeps_the_session(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::About);

    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");
    click(&mut vcx, "settings-log-out-cancel");
    assert!(vcx.debug_bounds("settings-log-out-confirm").is_none());
    assert!(fake.log_outs.borrow().is_empty());
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));

    click(&mut vcx, "settings-log-out");
    click(&mut vcx, "settings-log-out-confirm");
    assert_eq!(fake.log_outs.borrow().as_slice(), &[session()]);
}

/// Leaving for the sign-in screen closes the window and its open dialog;
/// the focus goes back to what had it before the window opened.
#[gpui::test]
fn closing_drops_the_dialog_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    let before = vcx.update(|w, cx| {
        let h = cx.focus_handle();
        w.focus(&h, cx);
        h
    });
    open_tab(&mut vcx, &models, SettingsTab::About);
    click(&mut vcx, "settings-log-out");
    bounds(&mut vcx, "settings-log-out-confirm");

    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.show_connect();
            cx.notify();
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-window").is_none());
    assert!(vcx.update(|w, _| before.is_focused(w)), "focus came back");

    open_tab(&mut vcx, &models, SettingsTab::About);
    assert!(
        vcx.debug_bounds("settings-log-out-confirm").is_none(),
        "the old dialog is gone"
    );
}

#[gpui::test]
fn a_theme_tile_saves_the_theme(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    assert_eq!(vcx.update(|_, cx| view.read(cx).theme_choice()), "gunmetal");
    click(&mut vcx, "settings-theme-light");
    assert_eq!(
        fake.store.get(registry::THEME),
        Some(SettingValue::Text(Arc::from("light")))
    );
    click(&mut vcx, "settings-theme-system");
    assert_eq!(vcx.update(|_, cx| view.read(cx).theme_choice()), "system");
}

/// Tab reaches the theme tiles, arrows move the pick and Enter picks.
#[gpui::test]
fn the_theme_tiles_work_from_the_keyboard(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Appearance);
    let choice = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).theme_choice());
    // Tab past the search field and the nav tabs to the first tile.
    for _ in 0..12 {
        vcx.simulate_keystrokes("tab");
        if vcx
            .update(|w, cx| view.read(cx).theme_tile_focused(w))
            .is_some()
        {
            break;
        }
    }
    assert_eq!(
        vcx.update(|w, cx| view.read(cx).theme_tile_focused(w)),
        Some(0)
    );
    vcx.simulate_keystrokes("enter");
    assert_eq!(choice(&mut vcx), "dark");
    vcx.simulate_keystrokes("right");
    assert_eq!(choice(&mut vcx), "neon-glow");
    assert_eq!(
        vcx.update(|w, cx| view.read(cx).theme_tile_focused(w)),
        Some(1)
    );
    vcx.simulate_keystrokes("left left");
    assert_eq!(choice(&mut vcx), "system");
}
