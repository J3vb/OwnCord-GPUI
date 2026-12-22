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
use std::time::Duration;

use feat_settings::advanced::{ClearState, RESULT_SHOWN};
use feat_settings::{SettingsActions, SettingsWindow, notifications};
use gpui::{
    App, AppContext as _, Bounds, Entity, Pixels, SharedString, Task, TestAppContext,
    VisualTestContext, px, size,
};
use owncord_client::notify::Level;
use owncord_client::settings::registry;
use owncord_client::sounds::AppSound;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, MemberRow, NotificationLevel, Rev, ServerPolicies,
};
use owncord_client::types::{DeviceId, DeviceInfo, DeviceKind, SessionId, UserId};
use owncord_client::{
    DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError, SettingValue, SettingsStore,
};
use owncord_ui::import_card::{ImportCard, ImportDone, ImportRowState, ImportServer};
use owncord_viewmodel::{NotifyLevels, SettingsTab, TimeZone, ViewModels, fixtures};

/// How long each fake preview sounds.
const SOUND_LENGTH: Duration = Duration::from_millis(200);

struct Fake {
    store: Arc<SettingsStore>,
    log_outs: RefCell<Vec<SessionId>>,
    profile_saves: RefCell<Vec<ProfileChanges>>,
    profile_fails: RefCell<Option<ProfileEditError>>,
    profile_hold: std::cell::Cell<bool>,
    dm: std::cell::Cell<DmPrivacy>,
    dm_unavailable: std::cell::Cell<bool>,
    blocked: RefCell<Vec<UserId>>,
    /// The previews asked for; the n-th has id n.
    played: RefCell<Vec<AppSound>>,
    stopped: RefCell<Vec<u64>>,
    /// What the system says about notifications, and how often its settings
    /// were opened.
    allowed: std::cell::Cell<Option<bool>>,
    system_settings: std::cell::Cell<u32>,
    privacy_fails: RefCell<Option<PrivacyError>>,
    offer: RefCell<Vec<ImportServer>>,
    imports: std::cell::Cell<u32>,
    clears: std::cell::Cell<u32>,
    clear_fails: std::cell::Cell<bool>,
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
    fn update_profile(
        &self,
        _: SessionId,
        changes: ProfileChanges,
        cx: &mut App,
    ) -> Task<Result<(), ProfileEditError>> {
        self.0.profile_saves.borrow_mut().push(changes);
        if self.0.profile_hold.get() {
            return cx.background_executor().spawn(std::future::pending());
        }
        Task::ready(self.0.profile_fails.borrow_mut().take().map_or(Ok(()), Err))
    }
    fn dm_privacy(&self, _: SessionId, _: &mut App) -> Task<Result<DmPrivacy, PrivacyError>> {
        if self.0.dm_unavailable.get() {
            return Task::ready(Err(PrivacyError::Unavailable));
        }
        Task::ready(Ok(self.0.dm.get()))
    }
    fn set_dm_privacy(
        &self,
        _: SessionId,
        value: DmPrivacy,
        _: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        if let Some(e) = self.0.privacy_fails.borrow_mut().take() {
            return Task::ready(Err(e));
        }
        self.0.dm.set(value);
        Task::ready(Ok(value))
    }
    fn blocked_users(&self, _: SessionId, _: &mut App) -> Task<Result<Vec<UserId>, PrivacyError>> {
        Task::ready(Ok(self.0.blocked.borrow().clone()))
    }
    fn unblock(&self, _: SessionId, user: UserId, _: &mut App) -> Task<Result<(), PrivacyError>> {
        if let Some(e) = self.0.privacy_fails.borrow_mut().take() {
            return Task::ready(Err(e));
        }
        self.0.blocked.borrow_mut().retain(|u| *u != user);
        Task::ready(Ok(()))
    }
    fn notifications_allowed(&self, _: &mut App) -> Task<Option<bool>> {
        Task::ready(self.0.allowed.get())
    }
    fn open_notification_settings(&self, _: &mut App) {
        self.0.system_settings.set(self.0.system_settings.get() + 1);
    }
    fn play_sound(&self, sound: AppSound, _: &mut App) -> Option<(u64, Duration)> {
        self.0.played.borrow_mut().push(sound);
        Some((self.0.played.borrow().len() as u64, SOUND_LENGTH))
    }
    fn stop_sound(&self, id: u64, _: &mut App) {
        self.0.stopped.borrow_mut().push(id);
    }
    fn import_offer(&self, _: &mut App) -> Task<Vec<ImportServer>> {
        Task::ready(self.0.offer.borrow().clone())
    }
    fn import_now(&self, _: &mut App) -> Option<ImportDone> {
        self.0.imports.set(self.0.imports.get() + 1);
        let offer = self.0.offer.borrow();
        (!offer.is_empty()).then(|| ImportDone {
            rows: offer
                .iter()
                .map(|s| (s.clone(), ImportRowState::Imported))
                .collect(),
            pins_missed: false,
            settings: 0,
        })
    }
    fn clear_image_cache(&self, cx: &mut App) -> Task<bool> {
        self.0.clears.set(self.0.clears.get() + 1);
        let ok = !self.0.clear_fails.get();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(1));
        cx.background_executor().spawn(async move {
            timer.await;
            ok
        })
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
    let store = Arc::new(SettingsStore::new());
    models.update(cx, |m, cx| {
        m.notify_levels.update(cx, |l, _| {
            *l = NotifyLevels::new(Arc::default(), Arc::clone(&store));
        });
    });
    let fake = Rc::new(Fake {
        store,
        log_outs: RefCell::default(),
        profile_saves: RefCell::default(),
        profile_fails: RefCell::default(),
        profile_hold: std::cell::Cell::new(false),
        dm: std::cell::Cell::new(DmPrivacy {
            allow_member_dms: true,
            message_requests: true,
        }),
        dm_unavailable: std::cell::Cell::new(false),
        played: RefCell::default(),
        allowed: std::cell::Cell::default(),
        system_settings: std::cell::Cell::default(),
        stopped: RefCell::default(),
        blocked: RefCell::new(vec![UserId::new(2).unwrap(), UserId::new(77).unwrap()]),
        privacy_fails: RefCell::default(),
        offer: RefCell::default(),
        imports: std::cell::Cell::new(0),
        clears: std::cell::Cell::new(0),
        clear_fails: std::cell::Cell::new(false),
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

/// Scrolls the page until `name` is in view.
fn reveal(vcx: &mut VisualTestContext, name: &'static str) {
    let pane = bounds(vcx, "settings-window");
    let b = bounds(vcx, name);
    let low = b.bottom() + px(24.) - pane.bottom();
    let high = pane.top() + px(66.) - b.top();
    let dy = if low > px(0.) {
        -low
    } else if high > px(0.) {
        high
    } else {
        return;
    };
    vcx.simulate_event(gpui::ScrollEvent {
        position: pane.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), dy)),
        ..Default::default()
    });
    vcx.run_until_parked();
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    reveal(vcx, name);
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

    // The user bar opens the nav's first tab, Account; a tab that is not
    // built yet shows the first built page and is not in the nav.
    open_tab(&mut vcx, &models, SettingsTab::ALL[0]);
    let w = bounds(&mut vcx, "settings-window");
    assert!((f32::from(w.size.width) - (1280. - 2. * 115.2)).abs() < 1.);
    bounds(&mut vcx, "settings-profile-name");
    open_tab(&mut vcx, &models, SettingsTab::Logs);
    bounds(&mut vcx, "settings-profile-name");
    assert!(
        vcx.debug_bounds("settings-tab-logs").is_none(),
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

fn own_row_changes(vcx: &mut VisualTestContext, models: &Entity<ViewModels>, row: MemberRow) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(50),
                    vec![DeltaKind::MemberChanged { row: Arc::new(row) }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn owl() -> MemberRow {
    let mut row = MemberRow::new(UserId::new(1).unwrap(), "owl").with_display_name(Some("Owl"));
    row.about = Some(Arc::from("hoots at night"));
    row.banner_color = Some(Arc::from("#C0506F"));
    row
}

fn name_value(vcx: &mut VisualTestContext, view: &Entity<SettingsWindow>) -> String {
    vcx.update(|_, cx| view.read(cx).profile().current(cx).display_name)
}

fn type_name(vcx: &mut VisualTestContext, text: &str) {
    click(vcx, "settings-profile-name");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

#[gpui::test]
fn the_profile_starts_from_the_own_row_and_saves_only_what_changed(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    assert_eq!(name_value(&mut vcx, &view), "Owl");
    let banner = vcx.update(|_, cx| view.read(cx).profile().current(cx).banner_color);
    assert_eq!(
        banner.as_deref(),
        Some("#c0506f"),
        "colours compare lower case"
    );
    bounds(&mut vcx, "settings-profile-preview");

    type_name(&mut vcx, "Night Owl");
    click(&mut vcx, "settings-banner-none");
    click(&mut vcx, "settings-profile-save");
    assert_eq!(
        *fake.profile_saves.borrow(),
        vec![ProfileChanges {
            display_name: Some("Night Owl".into()),
            about: None,
            banner_color: Some(String::new()),
        }]
    );
    bounds(&mut vcx, "settings-profile-status");
    assert!(!vcx.update(|_, cx| view.read(cx).profile().dirty(cx)));

    // The server's echo changes nothing; a later change elsewhere shows.
    own_row_changes(
        &mut vcx,
        &models,
        owl().with_display_name(Some("Night Owl")),
    );
    let mut echoed = owl().with_display_name(Some("Night Owl"));
    echoed.banner_color = None;
    own_row_changes(&mut vcx, &models, echoed);
    assert!(!vcx.update(|_, cx| view.read(cx).profile().dirty(cx)));
    own_row_changes(&mut vcx, &models, owl().with_display_name(Some("Barn Owl")));
    assert_eq!(name_value(&mut vcx, &view), "Barn Owl");
}

#[gpui::test]
fn a_bad_name_or_a_failed_save_keeps_the_edits_and_says_why(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);

    type_name(&mut vcx, &"x".repeat(33));
    click(&mut vcx, "settings-profile-save");
    assert!(fake.profile_saves.borrow().is_empty(), "no request");
    let problem = vcx.update(|_, cx| view.read(cx).profile().field_problem(cx));
    assert_eq!(problem, Some(owncord_ui::Key::ProfileNameTooLong));

    type_name(&mut vcx, "Owlet");
    *fake.profile_fails.borrow_mut() = Some(ProfileEditError::RateLimited);
    click(&mut vcx, "settings-profile-save");
    assert_eq!(fake.profile_saves.borrow().len(), 1);
    let state = vcx.update(|_, cx| view.read(cx).profile().state);
    assert_eq!(
        state,
        feat_settings::profile::SaveState::Failed(owncord_ui::Key::ProfileRateLimited)
    );
    assert_eq!(name_value(&mut vcx, &view), "Owlet");
    assert!(vcx.update(|_, cx| view.read(cx).profile().dirty(cx)));
    // A server change while editing does not wipe the edits.
    own_row_changes(&mut vcx, &models, owl().with_display_name(Some("Barn Owl")));
    assert_eq!(name_value(&mut vcx, &view), "Owlet");
}

#[gpui::test]
fn leaving_with_unsaved_changes_asks_first(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    type_name(&mut vcx, "Owlet");

    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    click(&mut vcx, "settings-unsaved-cancel");
    assert_eq!(name_value(&mut vcx, &view), "Owlet", "Keep editing keeps");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
    click(&mut vcx, "settings-unsaved-confirm");
    assert_eq!(open_now(&mut vcx, &models), None, "Discard closes");
    assert_eq!(name_value(&mut vcx, &view), "Owl");

    // Nothing changed: no question.
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-tab-about");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::About));
    click(&mut vcx, "settings-edit-profile");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Account));
}

#[gpui::test]
fn the_server_colour_stays_on_offer_and_spaces_alone_change_nothing(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let mut custom = owl();
    custom.banner_color = Some(Arc::from("#123456"));
    own_row_changes(&mut vcx, &models, custom);
    open_tab(&mut vcx, &models, SettingsTab::Account);
    click(&mut vcx, "settings-banner-none");
    bounds(&mut vcx, "settings-banner-123456");
    click(&mut vcx, "settings-banner-123456");
    let dirty = |vcx: &mut VisualTestContext| vcx.update(|_, cx| view.read(cx).profile().dirty(cx));
    assert!(!dirty(&mut vcx), "back to the server's colour");

    type_name(&mut vcx, " Owl ");
    assert!(!dirty(&mut vcx), "spaces the server trims are no change");
    click(&mut vcx, "settings-profile-save");
    assert!(fake.profile_saves.borrow().is_empty());

    // An empty colour from the server is no colour.
    let mut cleared = owl();
    cleared.banner_color = Some(Arc::from(""));
    own_row_changes(&mut vcx, &models, cleared);
    let banner = vcx.update(|_, cx| view.read(cx).profile().current(cx).banner_color);
    assert_eq!(banner, None);
    assert!(vcx.debug_bounds("settings-banner-").is_none());
    assert!(!dirty(&mut vcx));
}

#[gpui::test]
fn a_change_elsewhere_fills_untouched_fields_and_one_save_runs_at_a_time(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    own_row_changes(&mut vcx, &models, owl());
    open_tab(&mut vcx, &models, SettingsTab::Account);
    type_name(&mut vcx, "Owlet");

    let mut elsewhere = owl();
    elsewhere.about = Some(Arc::from("new about"));
    own_row_changes(&mut vcx, &models, elsewhere);
    let now = vcx.update(|_, cx| view.read(cx).profile().current(cx));
    assert_eq!(now.display_name, "Owlet", "the edit stays");
    assert_eq!(now.about, "new about", "the untouched field follows");

    fake.profile_hold.set(true);
    click(&mut vcx, "settings-profile-save");
    type_name(&mut vcx, "Owlets");
    click(&mut vcx, "settings-profile-save");
    assert_eq!(
        *fake.profile_saves.borrow(),
        vec![ProfileChanges {
            display_name: Some("Owlet".into()),
            ..ProfileChanges::default()
        }],
        "one request; the about from elsewhere is not sent back"
    );
    let state = vcx.update(|_, cx| view.read(cx).profile().state);
    assert_eq!(state, feat_settings::profile::SaveState::Saving);
}

#[gpui::test]
fn a_notification_switch_saves_at_once_and_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let badge = |fake: &Fake| fake.store.get(registry::UNREAD_BADGE);
    assert_eq!(badge(&fake), Some(SettingValue::Bool(true)));

    click(&mut vcx, "settings-unread_badge-off");
    assert_eq!(badge(&fake), Some(SettingValue::Bool(false)));
    vcx.simulate_keystrokes("left");
    vcx.run_until_parked();
    assert_eq!(
        badge(&fake),
        Some(SettingValue::Bool(true)),
        "arrows flip it"
    );
    click(&mut vcx, "settings-desktop-off");
    assert_eq!(
        fake.store.get(registry::DESKTOP_NOTIFICATIONS),
        Some(SettingValue::Bool(false))
    );
    click(&mut vcx, "settings-flash_taskbar-off");
    click(&mut vcx, "settings-suppress_everyone-on");
    assert_eq!(
        fake.store.get(registry::FLASH_TASKBAR),
        Some(SettingValue::Bool(false))
    );
    assert_eq!(
        fake.store.get(registry::SUPPRESS_EVERYONE),
        Some(SettingValue::Bool(true))
    );
}

#[gpui::test]
fn the_permission_row_follows_what_the_system_says(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    assert!(
        vcx.debug_bounds("settings-permission").is_none(),
        "a system without the switch has no row"
    );

    // Blocked in the system's settings while the window stood behind them.
    fake.allowed.set(Some(false));
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-permission").is_some());
    click(&mut vcx, "settings-permission-allow");
    assert_eq!(fake.system_settings.get(), 1);

    fake.allowed.set(Some(true));
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-permission").is_some());
    assert!(vcx.debug_bounds("settings-permission-allow").is_none());
}

/// Presses and lets go of `key`: a focused control acts on the release.
fn press(vcx: &mut VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}

#[gpui::test]
fn a_sound_tile_switches_its_sound_and_its_arrow_only_plays_it(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let on = |fake: &Fake| fake.store.get(registry::SOUND_JOIN_LEAVE);

    click(&mut vcx, "settings-sound_join_leave");
    assert_eq!(on(&fake), Some(SettingValue::Bool(false)));
    assert!(fake.played.borrow().is_empty());
    press(&mut vcx, "space");
    assert_eq!(on(&fake), Some(SettingValue::Bool(true)));
    press(&mut vcx, "enter");
    assert_eq!(on(&fake), Some(SettingValue::Bool(false)));
    press(&mut vcx, "enter");

    // Off or not, the arrow plays the tile's sounds one after another.
    click(&mut vcx, "settings-sound_join_leave");
    click(&mut vcx, "settings-sound_join_leave-play");
    assert_eq!(
        on(&fake),
        Some(SettingValue::Bool(false)),
        "the arrow is not the switch"
    );
    assert_eq!(*fake.played.borrow(), vec![AppSound::Join]);
    let step = SOUND_LENGTH + notifications::PREVIEW_GAP;
    vcx.executor().advance_clock(step);
    vcx.run_until_parked();
    assert_eq!(*fake.played.borrow(), vec![AppSound::Join, AppSound::Leave]);

    // Another arrow cuts this one; its own arrow stops it for good.
    click(&mut vcx, "settings-sound_message-play");
    assert_eq!(*fake.stopped.borrow(), vec![2]);
    click(&mut vcx, "settings-sound_message-play");
    assert_eq!(*fake.stopped.borrow(), vec![2, 3]);
    vcx.executor().advance_clock(step * 5);
    vcx.run_until_parked();
    assert_eq!(fake.played.borrow().len(), 3, "nothing goes on in the back");

    // The arrow from the keyboard: one press plays, the next one stops.
    press(&mut vcx, "enter");
    assert_eq!(fake.played.borrow().len(), 4);
    assert_eq!(fake.stopped.borrow().len(), 2);
    press(&mut vcx, "space");
    assert_eq!(fake.played.borrow().len(), 4);
    assert_eq!(fake.stopped.borrow().len(), 3);
}

#[gpui::test]
fn a_preview_ends_with_the_page(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-sound_mute_deafen-play");
    open_tab(&mut vcx, &models, SettingsTab::About);
    assert_eq!(*fake.stopped.borrow(), vec![1]);

    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-sound_mute_deafen-play");
    vcx.simulate_keystrokes("escape");
    vcx.executor().advance_clock(Duration::from_secs(10));
    vcx.run_until_parked();
    assert_eq!(*fake.stopped.borrow(), vec![1, 2]);
    assert_eq!(fake.played.borrow().len(), 2);
}

#[gpui::test]
fn volume_and_style_save_at_once_and_the_slider_opens_where_it_was(cx: &mut TestAppContext) {
    let (_, fake, mut vcx, models) = open(cx);
    fake.store
        .set(registry::SOUND_VOLUME, SettingValue::Int(20))
        .unwrap();
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let volume = |fake: &Fake| fake.store.get(registry::SOUND_VOLUME);
    assert_eq!(
        volume(&fake),
        Some(SettingValue::Int(20)),
        "opening is no change"
    );

    reveal(&mut vcx, "settings-sound-volume");
    let bar = bounds(&mut vcx, "settings-sound-volume");
    vcx.simulate_click(bar.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(volume(&fake), Some(SettingValue::Int(50)));
    assert_eq!(
        *fake.played.borrow(),
        vec![AppSound::Message],
        "letting go plays the new volume"
    );

    click(&mut vcx, "settings-sound-style-classic");
    let style = |fake: &Fake| fake.store.get(registry::SOUND_STYLE);
    assert_eq!(style(&fake), Some(SettingValue::Text("classic".into())));
    vcx.simulate_keystrokes("right");
    vcx.run_until_parked();
    assert_eq!(style(&fake), Some(SettingValue::Text("modern".into())));
}

#[gpui::test]
fn the_dm_switches_save_through_the_server_and_a_refusal_keeps_its_value(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    click(&mut vcx, "settings-message-requests-off");
    assert!(!fake.dm.get().message_requests);

    click(&mut vcx, "settings-allow-member-dms-off");
    assert!(!fake.dm.get().allow_member_dms);
    // Requests cannot change while member DMs are off.
    click(&mut vcx, "settings-message-requests-on");
    assert!(!fake.dm.get().message_requests);

    *fake.privacy_fails.borrow_mut() = Some(PrivacyError::RateLimited);
    click(&mut vcx, "settings-allow-member-dms-on");
    let state = vcx.update(|_, cx| view.read(cx).privacy().clone());
    assert_eq!(
        state.dm,
        feat_settings::privacy::Load::Ready(DmPrivacy {
            allow_member_dms: false,
            message_requests: false,
        })
    );
    assert_eq!(state.dm_problem, Some(owncord_ui::Key::PrivacyRateLimited));
}

#[gpui::test]
fn unblock_removes_the_row_once_the_server_agrees(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    fake.dm_unavailable.set(true);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    assert!(
        vcx.debug_bounds("settings-allow-member-dms-on").is_none(),
        "a server without the route shows no switches"
    );
    bounds(&mut vcx, "settings-unblock-77");

    *fake.privacy_fails.borrow_mut() = Some(PrivacyError::Failed);
    click(&mut vcx, "settings-unblock-2");
    bounds(&mut vcx, "settings-unblock-2");
    let problem = vcx.update(|_, cx| view.read(cx).privacy().blocks_problem);
    assert_eq!(problem, Some(owncord_ui::Key::PrivacySaveFailed));

    click(&mut vcx, "settings-unblock-2");
    assert!(vcx.debug_bounds("settings-unblock-2").is_none());
    assert_eq!(*fake.blocked.borrow(), vec![UserId::new(77).unwrap()]);
}

#[gpui::test]
fn a_reply_from_an_earlier_visit_is_dropped(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let first = vcx.update(|_, cx| view.read(cx).privacy().generation);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let state = vcx.update(|_, cx| view.read(cx).privacy().clone());
    assert!(state.generation > first, "a reopen is a new load");
    assert!(
        !state.owns(session(), first),
        "the old load's replies no longer fit"
    );
    assert!(state.owns(session(), state.generation));
}

#[gpui::test]
fn the_keybinds_page_lists_bound_keys_and_drops_rows_without_one(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Keybinds);
    click(&mut vcx, "settings-tab-keybinds");
    assert_eq!(open_now(&mut vcx, &models), Some(SettingsTab::Keybinds));
    // Only the settings keys are bound here: Escape closes settings, and
    // the fixed edit key needs no binding. The chat's keys are not bound,
    // so their rows stay out.
    bounds(&mut vcx, "keybind-KeybindsCloseOverlay");
    bounds(&mut vcx, "keybind-KeybindsEditLast");
    assert!(
        vcx.debug_bounds("keybind-KeybindsQuickSwitcher").is_none(),
        "no key, no row"
    );
    assert!(vcx.debug_bounds("keybind-KeybindsNextChannel").is_none());
}

const SERVER: &str = "chat.example:8443";

fn channel(id: i64) -> ChannelId {
    ChannelId::new(id).unwrap()
}

#[gpui::test]
fn the_levels_save_at_once_and_the_server_row_names_what_counts(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    click(&mut vcx, "settings-level-all");
    let global = fake.store.get(registry::NOTIFICATION_LEVEL);
    assert_eq!(global, Some(SettingValue::Text("all".into())));
    let shown = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        let page = view.read_with(vcx, |v, _| v.notifications().clone());
        page.read_with(vcx, |p, cx| p.server_level_shown(cx).unwrap().to_string())
    };
    assert_eq!(shown(&mut vcx), "Follow global setting");

    let mut policies = ServerPolicies::default();
    policies.notification_default = NotificationLevel::Mentions;
    let kind = DeltaKind::PoliciesChanged {
        policies: Arc::new(policies),
    };
    models.update(&mut vcx, |m, cx| {
        m.apply_group(DeltaGroup::new(session(), Rev(9), vec![kind]), cx);
    });
    assert_eq!(shown(&mut vcx), "Use server default (Only @mentions)");
    click(&mut vcx, "settings-level-nothing");
    assert_eq!(shown(&mut vcx), "Follow global setting", "the louder one");

    // The menu: the third entry is "Only @mentions".
    click(&mut vcx, "settings-server-level");
    vcx.simulate_keystrokes("down down down enter");
    assert_eq!(shown(&mut vcx), "Only @mentions");
    click(&mut vcx, "settings-server-level");
    vcx.simulate_keystrokes("down enter");
    assert_eq!(shown(&mut vcx), "Follow global setting");
}

/// Edge cases: a channel that is gone is still listed, and a list that gets
/// shorter under the keyboard keeps the focus.
#[gpui::test]
fn muted_channels_and_overrides_are_listed_with_a_way_back(cx: &mut TestAppContext) {
    let (view, _, mut vcx, models) = open(cx);
    open_tab(&mut vcx, &models, SettingsTab::Notifications);
    let page = view.read_with(&vcx, |v, _| v.notifications().clone());
    let listed = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        page.read_with(vcx, |p, _| p.listed())
    };
    assert_eq!(listed(&mut vcx), [vec![], vec![]]);

    let levels = models.read_with(&vcx, |m, _| m.notify_levels.clone());
    let hour = Some(Duration::from_secs(3600));
    levels.update(&mut vcx, |l, cx| {
        l.mute(SERVER, channel(1), hour, cx);
        l.mute(SERVER, channel(2), None, cx);
        l.mute(SERVER, channel(900), None, cx);
        l.mute("other.example", channel(1), None, cx);
        l.set_channel_level(SERVER, channel(2), Some(Level::Nothing), cx);
    });
    let [muted, own] = listed(&mut vcx);
    let names: Vec<&str> = muted.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["#general", "#games", "Channel 900"]);
    assert!(muted[0].1.as_ref().unwrap().starts_with("Until "));
    assert_eq!(muted[1].1, None);
    assert_eq!(own, [("#games".to_owned(), Some("Nothing".to_owned()))]);

    // Enter on one button after the other: the focus moves on by itself.
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|w, cx| page.read(cx).focused_row(w).map(ChannelId::get))
    };
    for _ in 0..80 {
        if focused(&mut vcx) == Some(2) {
            break;
        }
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
    }
    for next in [Some(900), Some(1), None] {
        press(&mut vcx, "enter");
        assert_eq!(focused(&mut vcx), next);
    }
    assert!(listed(&mut vcx)[0].is_empty());
    click(&mut vcx, "settings-level-reset-2");
    assert_eq!(listed(&mut vcx), [vec![], vec![]]);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(open_now(&mut vcx, &models), None, "the window has the keys");
}

/// UI-34: Advanced offers the import again, only while the current client
/// has servers; the row comes back after Done.
#[gpui::test]
fn advanced_offers_the_import_only_when_there_is_one(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let card =
        |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.advanced().card().clone());
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    bounds(&mut vcx, "settings-clear-images");
    assert!(vcx.debug_bounds("settings-import").is_none());
    let find = |vcx: &mut VisualTestContext| {
        click(vcx, "settings-search");
        vcx.simulate_input("import");
        vcx.run_until_parked();
        vcx.update(|_, cx| view.read(cx).visible_tabs(cx))
    };
    assert!(find(&mut vcx).is_empty());
    click(&mut vcx, "settings-close");

    fake.offer.borrow_mut().push(ImportServer {
        key: "home.example".into(),
        name: "Home".into(),
        address: "home.example:8443".into(),
    });
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(find(&mut vcx), vec![SettingsTab::Advanced]);
    click(&mut vcx, "settings-import");
    assert_eq!(card(&mut vcx), ImportCard::Offer);
    bounds(&mut vcx, "import-card");
    assert_eq!(fake.imports.get(), 0, "opening the card imports nothing");
    vcx.update(|_, cx| view.update(cx, |v, cx| v.import_now(cx)));
    vcx.run_until_parked();
    assert_eq!(fake.imports.get(), 1);
    bounds(&mut vcx, "import-done");
    bounds(&mut vcx, "import-row-home.example");

    // The result does not wait for the next visit.
    click(&mut vcx, "settings-close");
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    assert_eq!(card(&mut vcx), ImportCard::Hidden);
    bounds(&mut vcx, "settings-import");
}

#[gpui::test]
fn clear_image_cache_runs_once_at_a_time_and_says_how_it_went(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let state = |vcx: &mut VisualTestContext| vcx.read_entity(&view, |v, _| v.advanced().clear());
    let wait = |vcx: &mut VisualTestContext, time| {
        vcx.executor().advance_clock(time);
        vcx.run_until_parked();
    };
    open_tab(&mut vcx, &models, SettingsTab::Advanced);
    click(&mut vcx, "settings-clear-images");
    click(&mut vcx, "settings-clear-images");
    assert_eq!(state(&mut vcx), ClearState::Running);
    assert_eq!(fake.clears.get(), 1);
    wait(&mut vcx, std::time::Duration::from_secs(1));
    assert_eq!(state(&mut vcx), ClearState::Cleared);
    wait(&mut vcx, RESULT_SHOWN);
    assert_eq!(state(&mut vcx), ClearState::Ready);

    fake.clear_fails.set(true);
    click(&mut vcx, "settings-clear-images");
    wait(&mut vcx, std::time::Duration::from_secs(1));
    assert_eq!(state(&mut vcx), ClearState::Failed);
}
