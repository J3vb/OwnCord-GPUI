//! The call view and the camera preview over fake pictures: what a user
//! presses, what they see, and what the app is asked.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "call/awake.rs"]
mod awake;
#[path = "call/camera_key.rs"]
mod camera_key;
#[path = "call/ended.rs"]
mod ended;
#[path = "call/full.rs"]
mod full;
#[path = "call/keyboard.rs"]
mod keyboard;
#[path = "call/mini.rs"]
mod mini;
#[path = "call/music.rs"]
mod music;
#[path = "call/own_screen.rs"]
mod own_screen;
#[path = "call/people.rs"]
mod people;
#[path = "call/popout.rs"]
mod popout;
#[path = "call/sending.rs"]
mod sending;
#[path = "call/share.rs"]
mod share;
#[path = "call/small.rs"]
mod small;
#[path = "call/stream_info.rs"]
mod stream_info;
#[path = "call/unseen.rs"]
mod unseen;
#[path = "call/volumes.rs"]
mod volumes;
#[path = "call/watching.rs"]
mod watching;
#[path = "call/why_off.rs"]
mod why_off;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_voice_ui::call_view::CONTROLS_IDLE;
use feat_voice_ui::{CallActions, CallUi, EachPreview};
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, IntoElement, Modifiers, MouseButton,
    ParentElement as _, Pixels, Point, Render, Size, Styled as _, Task, TestAppContext,
    VisualTestContext, Window, div, point, px, size,
};
use owncord_client::settings::registry;
use owncord_client::test_support::{FakePictures, video_channel};
use owncord_client::types::{
    CallMedia, CallStatus, CameraProblem, CameraState, ChannelId, DeviceId, DeviceInfo, DeviceKind,
    EngineState, JoinAttempt, PeerVolume, PictureSize, RequestId, ScreenShare, ScreenShareProblem,
    ScreenShareState, ScreenSource, SessionId, ShareableScreen, SoundApp, SoundAppId,
    SoundShareProblem, SoundSource, UserId, VideoKind, VideoSource, VideoViews, VoiceOwner,
};
use owncord_client::{PeerSound, SettingValue, SettingsStore};
use owncord_viewmodel::{CallGrid, TimeZone, ViewModels, VoiceControl, fixtures};

/// Longer than the least time between two pictures of a surface.
const FRAME: Duration = Duration::from_millis(16);

const HD: PictureSize = PictureSize {
    width: 1280,
    height: 720,
};

#[derive(Debug, Clone, PartialEq)]
enum Asked {
    Key,
    Camera(bool),
    Share(Option<ScreenShare>, bool),
    Watching(Vec<UserId>),
    Music(Option<SoundAppId>),
    Listen(Option<UserId>),
    Leave(SessionId),
    Dm(UserId),
    Control(VoiceControl),
    MainWindow,
    KeepAbove(bool),
    Move,
}

struct Fake {
    views: VideoViews,
    store: Arc<SettingsStore>,
    asked: Rc<RefCell<Vec<Asked>>>,
    screens: share::Screens,
    music: music::Apps,
    voices: volumes::Voices,
    display: awake::Display,
    /// The call's window is on the shared screen.
    on_shared: Rc<Cell<bool>>,
}

impl CallActions for Fake {
    fn can_share_screens(&self) -> bool {
        true
    }
    fn desktop_picks(&self) -> Option<ScreenSource> {
        self.screens.asked_by_the_desktop()
    }
    fn shareable_screens(
        &self,
        _: &mut App,
    ) -> Task<Result<Vec<ShareableScreen>, ScreenShareProblem>> {
        Task::ready(self.screens.list())
    }
    fn screen_previews(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        each: EachPreview,
        cx: &mut App,
    ) -> Task<()> {
        self.screens.previews(sources, at_least, each, cx)
    }
    fn previews_show(&self) -> bool {
        self.screens.show.get()
    }
    fn share_screen(&self, share: Option<ScreenShare>, sound: bool, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Share(share, sound));
    }
    fn sound_apps(&self, _: &mut App) -> Task<Result<Vec<SoundApp>, SoundShareProblem>> {
        Task::ready(self.music.list())
    }
    fn share_music(&self, app: Option<SoundAppId>, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Music(app));
    }
    fn listen_to_music(&self, user: Option<UserId>, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Listen(user));
    }
    fn sound_volume(&self, session: SessionId, of: SoundSource, _: &App) -> u16 {
        fixtures::here(session);
        self.music.volume_of(of)
    }
    fn set_sound_volume(&self, session: SessionId, of: SoundSource, percent: u16, _: &mut App) {
        fixtures::here(session);
        self.music.set_volume_of(of, percent);
    }
    fn set_sound_muted(&self, session: SessionId, of: SoundSource, muted: bool, _: &mut App) {
        fixtures::here(session);
        self.music.set_volume_of(of, if muted { 0 } else { 100 });
    }
    fn peer_sound(&self, session: SessionId, user: UserId, _: &App) -> PeerSound {
        fixtures::here(session);
        self.voices.of(user)
    }
    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, _: &mut App) {
        fixtures::here(session);
        self.voices.set(user, PeerVolume::new(percent).into());
    }
    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, _: &mut App) {
        fixtures::here(session);
        self.voices.set(user, self.voices.of(user).mute(muted));
    }
    fn videos(&self) -> VideoViews {
        self.views.clone()
    }
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.store)
    }
    fn cameras(&self, _: &mut App) -> Task<Vec<DeviceInfo>> {
        Task::ready(vec![DeviceInfo {
            id: DeviceId("cam-1".into()),
            name: "Desk camera".into(),
            kind: DeviceKind::Camera,
            is_default: false,
        }])
    }
    fn set_camera(&self, on: bool, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Camera(on));
    }
    fn set_watching(&self, users: Vec<UserId>, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Watching(users));
    }
    fn key_down(&self, event: &gpui::KeyDownEvent, _: &mut App) -> bool {
        let shortcut = event.keystroke.modifiers.control && event.keystroke.key == "m";
        if shortcut {
            self.asked.borrow_mut().push(Asked::Key);
        }
        shortcut
    }
    fn set_voice_control(&self, control: VoiceControl, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Control(control));
    }
    fn leave(&self, session: SessionId, _: &mut App) {
        self.asked.borrow_mut().push(Asked::Leave(session));
    }
    fn open_dm(&self, session: SessionId, user: UserId, _: &mut App) {
        fixtures::here(session);
        self.asked.borrow_mut().push(Asked::Dm(user));
    }
    fn show_main_window(&self, _: &mut App) {
        self.asked.borrow_mut().push(Asked::MainWindow);
    }
    fn can_keep_above(&self, _: &Window) -> bool {
        true
    }
    fn keep_above(&self, _: &Window, on: bool) -> bool {
        self.asked.borrow_mut().push(Asked::KeepAbove(on));
        true
    }
    fn window_is_on(&self, _: &Window, _: ScreenSource, _: &mut App) -> Task<bool> {
        Task::ready(self.on_shared.get())
    }
    fn keep_display_on(&self, cx: &mut App) -> Task<()> {
        self.display.keep_on(cx)
    }
    fn start_move(&self, _: &Window) {
        self.asked.borrow_mut().push(Asked::Move);
    }
}

/// The two places the shell gives the call; a click on "elsewhere" stands
/// for the camera button of the voice panel.
struct Host {
    view: AnyView,
    preview: AnyView,
    listening: AnyView,
    picker: AnyView,
    mini: AnyView,
    /// What a person's volume menu shows of what they share.
    volumes: Option<AnyView>,
    /// The main pane shows something else.
    away: bool,
    /// Something else has the whole window, as the settings do.
    covered: bool,
    /// How often the window was drawn.
    draws: usize,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.draws += 1;
        div()
            .relative()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_none()
                    .w(px(200.))
                    .child(self.preview.clone())
                    .child(self.listening.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .children((!self.away).then(|| self.view.clone())),
            )
            .child(self.mini.clone())
            .children((self.volumes.clone()).map(|v| div().absolute().w(px(260.)).child(v)))
            .children((!self.covered).then(|| self.picker.clone()))
    }
}

struct Call {
    models: Entity<ViewModels>,
    host: Entity<Host>,
    ui: CallUi,
    store: Arc<SettingsStore>,
    asked: Rc<RefCell<Vec<Asked>>>,
    screens: share::Screens,
    music: music::Apps,
    voices: volumes::Voices,
    display: awake::Display,
    on_shared: Rc<Cell<bool>>,
    pictures: FakePictures,
    vcx: VisualTestContext,
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn user(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn camera(n: i64) -> VideoSource {
    VideoSource {
        user: user(n),
        kind: VideoKind::Camera,
    }
}

fn screen(n: i64) -> VideoSource {
    VideoSource {
        user: user(n),
        kind: VideoKind::Screen,
    }
}

impl Call {
    /// owl (this user), fox, heron, lynx and otter in Lounge: cameras of fox
    /// and lynx, heron's shared screen, and owl's camera as given.
    fn open(cx: &mut TestAppContext, own: CameraState, window: Size<Pixels>) -> Self {
        owncord_ui::testing::init(cx);
        let models = cx.update(|cx| {
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, session(), 5, cx);
            m
        });
        let (views, _stage) = video_channel();
        let mut pictures = FakePictures::new(&views);
        for source in [camera(1), camera(2), screen(3), camera(4)] {
            pictures.add(session(), source, HD, 80);
        }
        let store = Arc::new(SettingsStore::new());
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (screens, music) = (share::Screens::default(), music::Apps::default());
        let voices = volumes::Voices::default();
        let display = awake::Display::default();
        let on_shared = Rc::new(Cell::new(false));
        let fake = Fake {
            views,
            store: Arc::clone(&store),
            asked: Rc::clone(&asked),
            screens: screens.clone(),
            music: music.clone(),
            voices: voices.clone(),
            display: display.clone(),
            on_shared: Rc::clone(&on_shared),
        };
        let ui = cx.update(|cx| feat_voice_ui::init(&models, Rc::new(fake), cx));
        cx.update(|cx| {
            fixtures::lounge(&models, session(), 5, &[2, 4], &[3], cx);
            fixtures::call_with_camera(&models, session(), Duration::from_secs(5), own, cx);
            models.update(cx, |m, cx| m.open_call(cx));
        });
        let parts = ui.clone();
        let (host, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
            let (view, preview) = ((parts.view)(w, cx), (parts.preview)(w, cx));
            let picker = (parts.picker)(w, cx);
            let listening = (parts.listening)(w, cx);
            let mini = (parts.mini)(w, cx);
            cx.new(|_| Host {
                view,
                preview,
                listening,
                picker,
                mini,
                volumes: None,
                away: false,
                covered: false,
                draws: 0,
            })
        });
        let mut call = Self {
            models,
            host,
            ui,
            store,
            asked,
            screens,
            music,
            voices,
            display,
            on_shared,
            pictures,
            vcx,
        };
        call.frames(3);
        call
    }

    /// The connection of the call is lost for a moment.
    fn reconnects(&mut self) {
        let owner = VoiceOwner {
            session_id: session(),
            channel: ChannelId::new(fixtures::LOUNGE).unwrap(),
            join_attempt: JoinAttempt(1),
            request_id: RequestId::from_random_bytes([1; 16]),
        };
        let status = CallStatus::Held {
            owner,
            media: CallMedia {
                state: Some(EngineState::Reconnecting),
                was_connected: true,
                ..CallMedia::default()
            },
            moved: false,
        };
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    fn standard(cx: &mut TestAppContext) -> Self {
        Self::open(cx, CameraState::On, size(px(1200.), px(800.)))
    }

    /// The call is now the one of join `attempt` in `channel`.
    fn hold(&mut self, channel: i64, attempt: u64) {
        let owner = VoiceOwner {
            session_id: session(),
            channel: ChannelId::new(channel).unwrap(),
            join_attempt: JoinAttempt(attempt),
            request_id: RequestId::from_random_bytes([1; 16]),
        };
        let status = CallStatus::Held {
            owner,
            media: CallMedia {
                state: Some(EngineState::Connected { secured: true }),
                was_connected: true,
                ..CallMedia::default()
            },
            moved: false,
        };
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    /// Lets `n` frames of every source through.
    fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.vcx.run_until_parked();
            self.pictures.step();
            self.pass(FRAME);
        }
    }

    /// The frames the sources can still hand over in `n` steps.
    fn delivered(&mut self, n: usize) -> usize {
        let mut count = 0;
        for _ in 0..n {
            count += self.pictures.step();
            self.pass(FRAME);
        }
        count
    }

    fn pass(&mut self, time: Duration) {
        self.vcx.executor().advance_clock(time);
        self.vcx.run_until_parked();
    }

    fn shown(&mut self, name: &'static str) -> bool {
        self.vcx.run_until_parked();
        self.vcx.debug_bounds(name).is_some()
    }

    fn center(&mut self, name: &'static str) -> Point<Pixels> {
        self.vcx.run_until_parked();
        let bounds = self.vcx.debug_bounds(name);
        bounds.unwrap_or_else(|| panic!("no {name}")).center()
    }

    fn click(&mut self, name: &'static str) {
        let at = self.center(name);
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn hover(&mut self, at: Point<Pixels>) {
        self.vcx.simulate_mouse_move(at, None, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn grid<R>(&mut self, f: impl FnOnce(&CallGrid) -> R) -> R {
        self.vcx
            .update(|_, cx| f(self.models.read(cx).call_grid.read(cx)))
    }

    fn with_stage(&mut self, on: Option<VideoSource>) {
        self.vcx.update(|_, cx| {
            let grid = self.models.read(cx).call_grid.clone();
            grid.update(cx, |g, cx| {
                g.set_stage(on);
                cx.notify();
            });
        });
    }

    fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.asked.borrow_mut())
    }

    fn width(&mut self, name: &'static str) -> f32 {
        let bounds = self.vcx.debug_bounds(name);
        f32::from(bounds.unwrap_or_else(|| panic!("no {name}")).size.width)
    }
}

#[gpui::test]
fn a_shared_screen_waits_for_a_press_and_then_goes_on_the_stage(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    // Cameras play by themselves; the screen is not received.
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted.contains_key(&camera(2)) && !wanted.contains_key(&screen(3)));
    assert_eq!(c.asked(), []);
    assert!(c.shown("call-live-line"));

    c.click("play-screen-3");
    assert_eq!(c.asked(), [Asked::Watching(vec![user(3)])]);
    assert_eq!(c.grid(CallGrid::stage), None, "only watched");
    c.frames(2);
    let before = c.width("tile-screen-3");

    c.click("tile-screen-3");
    assert_eq!(c.grid(CallGrid::stage), Some(screen(3)));
    c.frames(2);
    let after = c.width("tile-screen-3");
    assert!(after > before, "the stage takes the room");
    // Each video is asked for in the size it is drawn at.
    let wanted = c.pictures.stage().wanted(session());
    let across = |s: VideoSource| wanted[&s].unwrap().width;
    assert!(across(screen(3)) > 2 * across(camera(2)));

    c.click("call-grid");
    assert_eq!(c.grid(CallGrid::stage), None);
    c.click("call-stage");
    assert_eq!(c.grid(CallGrid::stage), Some(screen(3)));

    // Stop watching: the server hears it, and nothing is received.
    let at = c.center("tile-screen-3");
    c.hover(at);
    c.click("tile-stop");
    assert_eq!(c.asked(), [Asked::Watching(vec![])]);
    assert!(
        !c.pictures
            .stage()
            .wanted(session())
            .contains_key(&screen(3))
    );
    assert!(c.shown("play-screen-3"));
}

#[gpui::test]
fn a_tiles_buttons_go_when_the_pointer_rests_or_leaves(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    assert!(!c.shown("tile-buttons"));
    let at = c.center("tile-camera-2");
    c.hover(at);
    assert!(c.shown("tile-buttons"));
    c.pass(CONTROLS_IDLE - Duration::from_millis(100));
    assert!(c.shown("tile-buttons"));
    c.hover(at + point(px(3.), px(0.)));
    c.pass(CONTROLS_IDLE - Duration::from_millis(100));
    assert!(c.shown("tile-buttons"), "a move starts the time again");
    c.pass(Duration::from_millis(200));
    assert!(!c.shown("tile-buttons"));
    c.hover(at);
    assert!(c.shown("tile-buttons"));
    let bar = c.center("call-line");
    c.hover(bar);
    assert!(!c.shown("tile-buttons"));

    // While its menu is open they stay.
    c.hover(at);
    c.click("tile-more");
    c.pass(CONTROLS_IDLE * 2);
    assert!(c.shown("tile-buttons"));
}

#[gpui::test]
fn f_and_escape_and_a_double_click_switch_the_full_screen(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("tile-camera-4");
    c.vcx.simulate_keystrokes("f");
    assert!(c.shown("call-full-screen"));
    assert!(!c.shown("call-dock"));
    assert!((c.width("call-full-screen") - 1200.).abs() < 1.);
    assert!(c.vcx.update(|w, _| w.is_fullscreen()));
    // Only what is seen is received.
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted[&camera(4)].is_some());
    assert_eq!(wanted[&camera(2)], None);

    c.vcx.simulate_keystrokes("escape");
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));
    assert!(!c.vcx.update(|w, _| w.is_fullscreen()));
    assert_eq!(c.grid(CallGrid::stage), Some(camera(4)), "as it was");

    // A third quick click does not end it again.
    let at = c.center("tile-camera-4");
    for clicks in [1, 2, 3] {
        c.vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count: clicks,
            modifiers: Modifiers::none(),
            first_mouse: false,
        });
        c.vcx.simulate_event(gpui::MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            click_count: clicks,
            modifiers: Modifiers::none(),
        });
    }
    assert!(c.shown("call-full-screen"));
    // Its owner turns the camera off: the call is back.
    c.vcx.update(|_, cx| {
        fixtures::lounge(&c.models, session(), 5, &[2], &[3], cx);
    });
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));
}

/// UI-70: the first click of a double click moves the tiles; the video
/// clicked goes over the whole screen, not the one that took its place.
#[gpui::test]
fn a_double_click_on_a_small_tile_shows_that_video(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("tile-camera-4");
    let at = c.center("tile-camera-2");
    for click_count in [1, 2] {
        c.vcx.simulate_event(gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            click_count,
            modifiers: Modifiers::none(),
            first_mouse: false,
        });
        c.vcx.simulate_event(gpui::MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            click_count,
            modifiers: Modifiers::none(),
        });
        c.vcx.run_until_parked();
    }
    let view = c.vcx.update(|_, cx| c.host.read(cx).view.clone());
    let view = view.downcast::<feat_voice_ui::CallView>().unwrap();
    let full = c.vcx.update(|_, cx| view.read(cx).full_screen());
    assert_eq!(full, Some(camera(2)));
}

#[gpui::test]
fn something_that_takes_the_focus_ends_the_full_screen(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.vcx.update(|w, _| w.activate_window());
    c.click("tile-camera-4");
    c.vcx.simulate_keystrokes("f");
    assert!(c.shown("call-full-screen"));

    // Another program in front leaves it.
    c.vcx.deactivate_window();
    c.vcx.run_until_parked();
    assert!(c.shown("call-full-screen"));
    c.vcx.update(|w, _| w.activate_window());
    c.vcx.run_until_parked();
    assert!(c.shown("call-full-screen"));

    // A dialog takes the focus.
    c.vcx.update(|w, cx| {
        let dialog = cx.focus_handle();
        w.focus(&dialog, cx);
    });
    c.vcx.run_until_parked();
    assert!(!c.shown("call-full-screen") && c.shown("call-dock"));
}

#[gpui::test]
fn nobody_sees_the_camera_before_it_is_turned_on(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    assert!(!c.pictures.stage().preview_wanted());
    c.click("call-camera");
    assert!(c.shown("camera-preview"));
    assert!(c.pictures.stage().preview_wanted());
    assert!(c.shown("camera-preview-line"), "the camera opens");
    c.frames(2);
    assert!(!c.shown("camera-preview-line"));
    assert_eq!(c.asked(), []);

    // Cancel, Escape and the button again all turn it off unseen.
    c.click("camera-cancel");
    assert!(!c.shown("camera-preview"));
    assert!(!c.pictures.stage().preview_wanted());
    c.click("call-camera");
    c.vcx.simulate_keystrokes("escape");
    assert!(!c.pictures.stage().preview_wanted());
    c.click("call-camera");
    c.click("call-camera");
    assert!(!c.pictures.stage().preview_wanted());
    assert_eq!(c.asked(), []);

    // Not before there is a picture of it.
    c.click("call-camera");
    c.click("camera-confirm");
    assert_eq!(c.asked(), []);
    c.frames(2);
    c.click("camera-confirm");
    assert_eq!(c.asked(), [Asked::Camera(true)]);
    assert!(!c.shown("camera-preview"));
}

/// The camera goes to the call it was looked at for, and to no other.
#[gpui::test]
fn a_preview_closes_when_the_call_becomes_another_one(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    c.click("call-camera");
    c.frames(2);
    c.hold(fixtures::GENERAL, 2);
    assert!(!c.shown("camera-preview"));
    assert!(!c.pictures.stage().preview_wanted());
    assert_eq!(c.asked(), []);
}

/// A call that ended keeps nothing of its videos, picker and preview (D-555).
#[gpui::test]
fn a_call_that_ended_leaves_nothing_behind(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    let mut attempt = 1;
    owncord_ui::testing::leaves_nothing_behind(cx, |_| {
        attempt += 1;
        c.hold(fixtures::GENERAL, attempt);
        c.click("call-camera");
        c.frames(3);
        assert!(c.shown("camera-preview"));
        c.with_stage(Some(screen(3)));
        c.frames(3);
        c.vcx.update(|_, cx| {
            c.models.update(cx, |m, cx| {
                m.set_call_status(CallStatus::Idle, std::time::Instant::now(), cx);
            });
        });
        c.frames(1);
        assert!(!c.shown("camera-preview"));
    });
}

/// Each join starts with nobody watched on the server, also one that goes on
/// with a call that was lost.
#[gpui::test]
fn the_watched_screens_are_named_again_after_a_rejoin(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("play-screen-3");
    assert_eq!(c.asked(), [Asked::Watching(vec![user(3)])]);
    c.hold(fixtures::LOUNGE, 1);
    assert_eq!(c.asked(), [], "the same join");
    c.hold(fixtures::LOUNGE, 2);
    assert_eq!(c.asked(), [Asked::Watching(vec![user(3)])]);
}

/// Only the user's own picture is swapped, and only here.
#[gpui::test]
fn the_own_camera_is_a_mirror_when_the_settings_say_so(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    let mirrored = |c: &mut Call| {
        assert!(c.delivered(1) > 1);
        c.pictures.mirrored()
    };
    assert_eq!(mirrored(&mut c), 0);
    let mirror = |c: &mut Call, on| {
        let set = c.store.set(registry::MIRROR_CAMERA, SettingValue::Bool(on));
        assert!(set.is_ok());
        c.vcx.run_until_parked();
    };
    mirror(&mut c, true);
    assert_eq!(mirrored(&mut c), 1);
    mirror(&mut c, false);
    assert_eq!(mirrored(&mut c), 0);
}

#[gpui::test]
fn a_camera_that_is_on_goes_off_with_one_press(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    c.click("call-camera");
    assert!(!c.shown("camera-preview"));
    assert_eq!(c.asked(), [Asked::Camera(false)]);
}

#[gpui::test]
fn a_camera_that_does_not_work_says_why(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    let stage = c.pictures.stage().clone();
    stage.preview_problem(Some(CameraProblem::Busy));
    c.click("call-camera");
    assert!(c.shown("camera-preview-line"));
    c.click("camera-confirm");
    assert_eq!(c.asked(), [], "there is nothing to show");
    // Another app let go of it.
    stage.preview_problem(None);
    c.pictures.add_preview(HD, 10);
    c.frames(2);
    assert!(!c.shown("camera-preview-line"));
    c.click("camera-confirm");
    assert_eq!(c.asked(), [Asked::Camera(true)]);
}

/// The preview must not keep the camera on where nobody sees it.
#[gpui::test]
fn a_preview_that_is_no_longer_drawn_lets_the_camera_go(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    c.pictures.add_preview(HD, 10);
    // Leaving the call view closes its preview.
    c.click("call-camera");
    assert!(c.pictures.stage().preview_wanted());
    let general = owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap();
    c.vcx.update(|_, cx| {
        let navigator = c.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), general);
            cx.notify();
        });
    });
    c.vcx.run_until_parked();
    assert!(!c.pictures.stage().preview_wanted());

    // The panel's preview whose place vanishes stops with its next frame.
    let press = Rc::clone(&c.ui.camera);
    c.vcx.update(|w, cx| press(w, cx));
    c.frames(2);
    assert!(c.pictures.stage().preview_wanted());
    let empty = c.vcx.update(|_, cx| AnyView::from(cx.new(|_| gpui::Empty)));
    c.host.update(&mut c.vcx, |h, cx| {
        h.preview = empty;
        cx.notify();
    });
    c.frames(2);
    c.pass(Duration::from_secs(2));
    c.frames(2);
    assert!(!c.pictures.stage().preview_wanted());
}

#[gpui::test]
fn pictures_stop_while_the_call_is_not_on_the_screen(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    assert!(c.delivered(4) > 0);
    let general = owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap();
    c.vcx.update(|_, cx| {
        let navigator = c.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), general);
            cx.notify();
        });
    });
    c.host.update(&mut c.vcx, |h, cx| {
        h.away = true;
        cx.notify();
    });
    c.vcx.run_until_parked();
    assert_eq!(c.delivered(4), 0);
    let wanted = c.pictures.stage().wanted(session());
    assert!(wanted.values().all(Option::is_none), "{wanted:?}");

    c.vcx.update(|_, cx| {
        c.models.update(cx, |m, cx| m.open_call(cx));
        c.host.update(cx, |h, cx| {
            h.away = false;
            cx.notify();
        });
    });
    c.vcx.run_until_parked();
    assert!(c.delivered(4) > 0);
}

#[gpui::test]
fn the_view_choices_are_kept_in_the_settings(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    assert!(c.shown("call-strip"));
    c.click("call-people");
    assert!(!c.shown("call-strip"));
    let kept = |c: &Call, key| c.store.get(key);
    assert_eq!(
        kept(&c, registry::CALL_STRIP),
        Some(SettingValue::Bool(false))
    );
    c.click("call-people");
    assert!(c.shown("call-strip"));
    // Cameras that wait for a click are not received until then.
    c.store
        .set(registry::AUTO_PLAY_CAMERAS, SettingValue::Bool(false))
        .unwrap();
    c.vcx.run_until_parked();
    assert!(
        !c.pictures
            .stage()
            .wanted(session())
            .contains_key(&camera(2))
    );
    c.click("play-camera-2");
    assert!(
        c.pictures
            .stage()
            .wanted(session())
            .contains_key(&camera(2))
    );
    let (keep, dm) = (&c.ui.keep_width, &c.ui.keep_dm_height);
    c.vcx.update(|_, cx| {
        keep(400, cx);
        dm(311, cx);
    });
    assert_eq!(
        kept(&c, registry::CALL_CHAT_WIDTH),
        Some(SettingValue::Int(400))
    );
    assert_eq!(
        kept(&c, registry::DM_CALL_HEIGHT),
        Some(SettingValue::Int(311))
    );
    c.vcx.run_until_parked();
    let choices = (c.models).read_with(&c.vcx, |m, cx| m.call_grid.read(cx).choices());
    assert_eq!((choices.chat_width, choices.dm_height), (400, 311));
}

#[gpui::test]
fn the_call_buttons_work_in_a_narrow_window_too(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(560.), px(480.)));
    let (dock, leave) = (
        c.vcx.debug_bounds("call-dock").unwrap(),
        c.vcx.debug_bounds("call-leave").unwrap(),
    );
    assert!(leave.right() <= dock.right(), "{leave:?} in {dock:?}");
    assert!(dock.right() <= px(560.), "{dock:?}");
    c.click("call-mute");
    c.click("call-deafen");
    let asked = c.asked();
    assert!(matches!(asked[0], Asked::Control(_)), "{asked:?}");
    c.click("call-leave");
    assert_eq!(c.asked(), [Asked::Leave(session())]);
}

/// The call view says when the call has no connection, in its own window too.
#[gpui::test]
fn a_call_that_reconnects_says_so(cx: &mut TestAppContext) {
    let mut c = Call::standard(cx);
    assert!(!c.shown("call-phase"));
    c.reconnects();
    assert!(c.shown("call-phase"));
}
