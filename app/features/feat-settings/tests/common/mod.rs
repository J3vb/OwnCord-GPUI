//! The settings window over a fake app, for the tests of this crate.

#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "each test file uses its own part; G-071: helpers are not #[test] fns"
)]

mod fake_account;
mod fake_keys;
pub mod fake_phones;
mod fake_standing;
pub mod fake_updates;
mod fake_uploads;
pub mod shares;

pub use fake_account::FakeAccount;
pub use fake_keys::FakeKeys;
pub use fake_standing::FakeStanding;
pub use fake_uploads::FakeUploads;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_settings::{
    MicMeter, RunningMicTest, SettingsActions, SettingsWindow, StepHeard, VoiceKeysApi,
};
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    Pixels, Render, RenderImage, SharedString, Styled as _, Subscription, Task, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use owncord_client::account::{AccountApi, BoxFuture};
use owncord_client::connection_test::StageResult;
use owncord_client::graphics::{CardProblem, GraphicsCard};
use owncord_client::logs::LogRing;
use owncord_client::my_uploads::UploadsApi;
use owncord_client::sounds::AppSound;
use owncord_client::standing::StandingApi;
use owncord_client::types::{
    DeviceId, DeviceInfo, DeviceKind, MicLevel, SessionId, UserId, UserStatus,
};
use owncord_client::{DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError, SettingsStore};
use owncord_ui::import_card::{ImportDone, ImportRowState, ImportServer};
use owncord_viewmodel::{NotifyLevels, SettingsTab, ViewModels, fixtures};

/// How long each fake preview sounds.
pub const SOUND_LENGTH: Duration = Duration::from_millis(200);

pub struct Fake {
    /// The version the app says it is.
    pub version: RefCell<SharedString>,
    pub store: Arc<SettingsStore>,
    pub log_outs: RefCell<Vec<SessionId>>,
    pub statuses: RefCell<Vec<(SessionId, UserStatus)>>,
    pub resets: std::cell::Cell<usize>,
    pub profile_saves: RefCell<Vec<ProfileChanges>>,
    pub profile_fails: RefCell<Option<ProfileEditError>>,
    pub profile_hold: std::cell::Cell<bool>,
    pub dm: std::cell::Cell<DmPrivacy>,
    pub dm_unavailable: std::cell::Cell<bool>,
    /// How long the server takes to change them.
    pub dm_delay: std::cell::Cell<Duration>,
    pub blocked: RefCell<Vec<UserId>>,
    /// The microphones, speakers and cameras that are connected.
    pub devices: RefCell<Vec<DeviceInfo>>,
    pub shares_screens: std::cell::Cell<bool>,
    /// The previews asked for; the n-th has id n.
    pub played: RefCell<Vec<AppSound>>,
    pub stopped: RefCell<Vec<u64>>,
    /// What the system says about notifications, and how often its settings
    /// were opened.
    pub allowed: std::cell::Cell<Option<bool>>,
    /// The login entry as the system has it, whether it refuses a change,
    /// and how long its answers take.
    pub login: std::cell::Cell<Option<bool>>,
    pub login_refuses: std::cell::Cell<bool>,
    pub login_delay: std::cell::Cell<Duration>,
    pub system_settings: std::cell::Cell<u32>,
    pub privacy_fails: RefCell<Option<PrivacyError>>,
    pub offer: RefCell<Vec<ImportServer>>,
    pub imports: std::cell::Cell<u32>,
    pub clears: std::cell::Cell<u32>,
    pub log_clears: std::cell::Cell<u32>,
    pub all_clears: std::cell::Cell<u32>,
    pub clear_fails: std::cell::Cell<bool>,
    pub account: Arc<FakeAccount>,
    pub uploads: Arc<FakeUploads>,
    /// The picture files asked for, and whether as the small preview.
    pub pictures: RefCell<BTreeMap<String, bool>>,
    pub standing: Arc<FakeStanding>,
    pub log: Arc<LogRing>,
    pub no_folder: std::cell::Cell<bool>,
    /// The connection tests asked for: the server, and with a microphone.
    pub tests: RefCell<Vec<(Option<SessionId>, bool)>>,
    /// What the next one finds; it goes on for ever after them if held.
    pub steps: RefCell<Vec<StageResult>>,
    pub test_hold: std::cell::Cell<bool>,
    /// What the watched microphone hears; each watcher holds a clone.
    pub level: Rc<std::cell::Cell<Option<MicLevel>>>,
    /// Whether a microphone test can be heard; each test holds a clone.
    pub mic_test: Rc<std::cell::Cell<bool>>,
    pub keys: std::cell::OnceCell<Rc<FakeKeys>>,
    /// The camera; each preview holds a clone.
    pub camera: Rc<()>,
    /// The graphics cards of the PC, and what is wrong with the picked one.
    pub cards: RefCell<(Vec<GraphicsCard>, Option<CardProblem>)>,
}

struct Preview(#[expect(dead_code, reason = "counted")] Rc<()>);

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().debug_selector(|| "fake-camera".into()).size_full()
    }
}

struct Meter(Rc<std::cell::Cell<Option<MicLevel>>>);

impl MicMeter for Meter {
    fn level(&self) -> Option<MicLevel> {
        self.0.get()
    }
}

struct MicTest(Rc<std::cell::Cell<bool>>);

impl RunningMicTest for MicTest {
    fn failed(&self) -> bool {
        !self.0.get()
    }
}

pub struct Actions(pub Rc<Fake>);

impl Actions {
    fn login_timer(&self, cx: &App) -> Task<()> {
        let delay = self.0.login_delay.get();
        if delay.is_zero() {
            Task::ready(())
        } else {
            cx.background_executor().timer(delay)
        }
    }
}

impl SettingsActions for Actions {
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.0.store)
    }
    fn audio_devices(&self, _: &mut App) -> Task<Vec<DeviceInfo>> {
        Task::ready(self.0.devices.borrow().clone())
    }
    fn watch_microphone(&self) -> Option<Box<dyn MicMeter>> {
        Some(Box::new(Meter(Rc::clone(&self.0.level))))
    }
    fn test_microphone(&self) -> Option<Box<dyn RunningMicTest>> {
        Some(Box::new(MicTest(Rc::clone(&self.0.mic_test))))
    }
    fn graphics_cards(&self, _: &mut App) -> (Task<Vec<GraphicsCard>>, Option<CardProblem>) {
        let (cards, problem) = self.0.cards.borrow().clone();
        (Task::ready(cards), problem)
    }
    fn can_share_screens(&self) -> bool {
        self.0.shares_screens.get()
    }
    fn camera_preview(&self, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| Preview(Rc::clone(&self.0.camera))).into()
    }
    fn reset_external_content(&self, _: &mut App) {
        self.0.resets.set(self.0.resets.get() + 1);
    }
    fn set_status(&self, session: SessionId, status: UserStatus, _: &mut App) {
        self.0.statuses.borrow_mut().push((session, status));
    }
    fn log_out(&self, session: SessionId, _: &mut App) {
        self.0.log_outs.borrow_mut().push(session);
    }
    fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
        cx: &mut App,
    ) -> Task<Result<(), ProfileEditError>> {
        fixtures::here(session);
        self.0.profile_saves.borrow_mut().push(changes);
        if self.0.profile_hold.get() {
            return cx.background_executor().spawn(std::future::pending());
        }
        Task::ready(self.0.profile_fails.borrow_mut().take().map_or(Ok(()), Err))
    }
    fn dm_privacy(&self, session: SessionId, _: &mut App) -> Task<Result<DmPrivacy, PrivacyError>> {
        fixtures::here(session);
        if self.0.dm_unavailable.get() {
            return Task::ready(Err(PrivacyError::Unavailable));
        }
        Task::ready(Ok(self.0.dm.get()))
    }
    fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        fixtures::here(session);
        if let Some(e) = self.0.privacy_fails.borrow_mut().take() {
            return Task::ready(Err(e));
        }
        self.0.dm.set(value);
        let delay = self.0.dm_delay.get();
        if delay.is_zero() {
            return Task::ready(Ok(value));
        }
        let timer = cx.background_executor().timer(delay);
        cx.background_executor().spawn(async move {
            timer.await;
            Ok(value)
        })
    }
    fn blocked_users(
        &self,
        session: SessionId,
        _: &mut App,
    ) -> Task<Result<Vec<UserId>, PrivacyError>> {
        fixtures::here(session);
        Task::ready(Ok(self.0.blocked.borrow().clone()))
    }
    fn unblock(
        &self,
        session: SessionId,
        user: UserId,
        _: &mut App,
    ) -> Task<Result<(), PrivacyError>> {
        fixtures::here(session);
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
    fn launch_at_login(&self, cx: &mut App) -> Task<Option<bool>> {
        let (now, timer) = (self.0.login.get(), self.login_timer(cx));
        cx.background_executor().spawn(async move {
            timer.await;
            now
        })
    }
    fn set_launch_at_login(&self, on: bool, cx: &mut App) -> Task<bool> {
        let done = !self.0.login_refuses.get();
        if done {
            self.0.login.set(Some(on));
        }
        let timer = self.login_timer(cx);
        cx.background_executor().spawn(async move {
            timer.await;
            done
        })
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
    fn import_now(&self, _: &mut App) -> Task<Option<ImportDone>> {
        self.0.imports.set(self.0.imports.get() + 1);
        let offer = self.0.offer.borrow();
        Task::ready((!offer.is_empty()).then(|| {
            ImportDone {
                rows: offer
                    .iter()
                    .map(|s| (s.clone(), ImportRowState::Imported))
                    .collect(),
                pins_missed: false,
                settings: 0,
            }
        }))
    }
    fn clear_image_cache(&self, cx: &mut App) -> Task<bool> {
        self.0.clears.set(self.0.clears.get() + 1);
        let ok = !self.0.clear_fails.get();
        let timer = cx.background_executor().timer(Duration::from_secs(1));
        cx.background_executor().spawn(async move {
            timer.await;
            ok
        })
    }
    fn clear_logs(&self, _: &mut App) -> Task<bool> {
        self.0.log_clears.set(self.0.log_clears.get() + 1);
        Task::ready(true)
    }
    fn clear_all(&self, _: &mut App) -> Task<bool> {
        self.0.all_clears.set(self.0.all_clears.get() + 1);
        Task::ready(!self.0.clear_fails.get())
    }
    fn account(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn AccountApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0.account) as Arc<dyn AccountApi>)
    }
    fn my_uploads(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn UploadsApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0.uploads) as Arc<dyn UploadsApi>)
    }

    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        fixtures::here(session);
        Some(Arc::clone(&self.0.standing) as Arc<dyn StandingApi>)
    }
    fn picture(
        &self,
        session: SessionId,
        id: &str,
        preview: bool,
        _: (u32, u32),
        _: &App,
    ) -> Option<Arc<RenderImage>> {
        fixtures::here(session);
        (self.0.pictures.borrow_mut()).insert(id.to_owned(), preview);
        None
    }
    fn watch_pictures(&self, _: Rc<dyn Fn(&mut App)>, _: &mut App) -> Option<Subscription> {
        None
    }
    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        cx.background_executor().spawn(work)
    }
    fn log(&self) -> Arc<LogRing> {
        Arc::clone(&self.0.log)
    }
    fn open_log_folder(&self, _: &mut App) -> bool {
        !self.0.no_folder.get()
    }
    fn connection_test(
        &self,
        session: Option<SessionId>,
        microphone: bool,
        heard: StepHeard,
    ) -> BoxFuture<'static, ()> {
        self.0.tests.borrow_mut().push((session, microphone));
        let (steps, hold) = (self.0.steps.borrow().clone(), self.0.test_hold.get());
        Box::pin(async move {
            for step in steps {
                heard(step);
            }
            if hold {
                std::future::pending::<()>().await;
            }
        })
    }
    fn voice_state(&self) -> String {
        "{ \"call\": \"left\" }".to_owned()
    }
    fn diagnostics_report(&self, tests: &[StageResult]) -> String {
        format!("report with {} steps", tests.len())
    }
    fn voice_keys(&self, cx: &mut App) -> Option<Rc<dyn VoiceKeysApi>> {
        let keys = self.0.keys.get_or_init(|| Rc::new(FakeKeys::new(cx)));
        Some(Rc::clone(keys) as Rc<dyn VoiceKeysApi>)
    }
    fn version(&self) -> SharedString {
        self.0.version.borrow().clone()
    }
}

pub fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

pub fn device(id: &str, name: &str, kind: DeviceKind) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(Arc::from(id)),
        name: Arc::from(name),
        kind,
        is_default: false,
    }
}

/// The app: default settings, two blocked users, an account without
/// two-factor or a recovery kit.
pub fn fake() -> Fake {
    Fake {
        store: Arc::new(SettingsStore::new()),
        log_outs: RefCell::default(),
        statuses: RefCell::default(),
        resets: std::cell::Cell::default(),
        profile_saves: RefCell::default(),
        profile_fails: RefCell::default(),
        profile_hold: std::cell::Cell::new(false),
        dm: std::cell::Cell::new(DmPrivacy {
            allow_member_dms: true,
            message_requests: true,
        }),
        dm_unavailable: std::cell::Cell::new(false),
        dm_delay: std::cell::Cell::default(),
        blocked: RefCell::new(vec![UserId::new(2).unwrap(), UserId::new(77).unwrap()]),
        devices: RefCell::new(vec![
            device("mic-1", "Desk mic", DeviceKind::AudioInput),
            device("out-1", "Headset", DeviceKind::AudioOutput),
            device("cam-1", "Webcam", DeviceKind::Camera),
        ]),
        shares_screens: std::cell::Cell::new(true),
        played: RefCell::default(),
        stopped: RefCell::default(),
        allowed: std::cell::Cell::default(),
        login: std::cell::Cell::new(Some(false)),
        login_refuses: std::cell::Cell::default(),
        login_delay: std::cell::Cell::default(),
        system_settings: std::cell::Cell::default(),
        privacy_fails: RefCell::default(),
        offer: RefCell::default(),
        imports: std::cell::Cell::default(),
        clears: std::cell::Cell::default(),
        log_clears: std::cell::Cell::default(),
        all_clears: std::cell::Cell::default(),
        clear_fails: std::cell::Cell::default(),
        account: Arc::default(),
        uploads: Arc::default(),
        pictures: RefCell::default(),
        standing: Arc::default(),
        log: Arc::default(),
        version: RefCell::new("9.9.9".into()),
        no_folder: std::cell::Cell::default(),
        tests: RefCell::default(),
        steps: RefCell::default(),
        test_hold: std::cell::Cell::default(),
        level: Rc::default(),
        mic_test: Rc::new(std::cell::Cell::new(true)),
        keys: std::cell::OnceCell::new(),
        camera: Rc::default(),
        cards: RefCell::default(),
    }
}

type Opened = (
    Entity<SettingsWindow>,
    Rc<Fake>,
    VisualTestContext,
    Entity<ViewModels>,
);

pub fn open(cx: &mut TestAppContext) -> Opened {
    open_on(cx, None)
}

/// The window built with Settings already open on `tab`.
pub fn open_on(cx: &mut TestAppContext, tab: Option<SettingsTab>) -> Opened {
    owncord_ui::testing::init(cx);
    cx.update(feat_settings::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        fixtures::load(&m, session(), 12, cx);
        m.read(cx).servers.clone().update(cx, |list, _| {
            let key = list.active().map(|e| e.key.clone()).unwrap();
            list.set_retention(&key, Some(30));
        });
        m.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
        m
    });
    let fake = Rc::new(fake());
    models.update(cx, |m, cx| {
        m.notify_levels.update(cx, |l, _| {
            *l = NotifyLevels::new(Arc::default(), Arc::clone(&fake.store));
        });
    });
    if let Some(tab) = tab {
        let navigator = cx.read_entity(&models, |m, _| m.navigator.clone());
        navigator.update(cx, |n, _| n.open_settings(tab));
    }
    let (m, actions) = (models.clone(), Rc::clone(&fake));
    let (view, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(800.)), move |w, cx| {
            cx.new(|cx| SettingsWindow::new(m, Rc::new(Actions(actions)), w, cx))
        });
    vcx.run_until_parked();
    (view, fake, vcx, models)
}

pub fn open_tab(vcx: &mut VisualTestContext, models: &Entity<ViewModels>, tab: SettingsTab) {
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_settings(tab);
            cx.notify();
        });
    });
    vcx.run_until_parked();
}

pub fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"))
}

/// Opens Edit profile on the Account page.
pub fn open_editor(vcx: &mut VisualTestContext) {
    click(vcx, "profile-edit-toggle");
}

/// Scrolls the open page until `name` is in view.
pub fn reveal(vcx: &mut VisualTestContext, name: &'static str) {
    let Some(pane) = vcx.debug_bounds("settings-window") else {
        return;
    };
    let b = bounds(vcx, name);
    let low = b.bottom() + px(24.) - pane.bottom();
    // The sample chat stays over the Appearance page: what is scrolled under
    // it cannot be pressed.
    let top = (vcx.debug_bounds("settings-appearance-preview"))
        .map_or(pane.top() + px(66.), |preview| preview.bottom() + px(8.));
    let high = top - b.top();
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

pub fn click(vcx: &mut VisualTestContext, name: &'static str) {
    reveal(vcx, name);
    let b = bounds(vcx, name);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// A double click at the place of `name`, whatever is there by the second
/// press.
pub fn double_click(vcx: &mut VisualTestContext, name: &'static str) {
    reveal(vcx, name);
    let position = bounds(vcx, name).center();
    for click_count in [1, 2] {
        vcx.simulate_event(gpui::MouseDownEvent {
            position,
            click_count,
            ..Default::default()
        });
        vcx.simulate_event(gpui::MouseUpEvent {
            position,
            click_count,
            ..Default::default()
        });
        vcx.run_until_parked();
    }
}

pub fn open_now(vcx: &mut VisualTestContext, models: &Entity<ViewModels>) -> Option<SettingsTab> {
    vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings())
}

/// Presses and lets go of `key`: a focused control acts on the release.
pub fn press(vcx: &mut VisualTestContext, key: &'static str) {
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    vcx.simulate_event(gpui::KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    vcx.run_until_parked();
}
