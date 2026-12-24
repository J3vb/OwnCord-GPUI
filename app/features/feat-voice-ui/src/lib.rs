//! `feat-voice-ui` (L5): the call view (`docs/design/UI-68.md`): the
//! cameras and shared screens of the call as tiles, on a stage or in a
//! grid, with the call's buttons below; and the camera preview (UI-72).
//!
//! The server shell shows both in places of its own ([`CallUi`]); it does
//! not know this crate.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-viewmodel`'s `CallGrid` and `owncord-client`).

pub mod bar;
pub mod call_view;
mod focus;
mod mini;
pub mod music;
pub mod popout;
pub mod preview;
pub mod share;
mod stream_info;
pub mod surface;
pub mod tile;
mod volume;
mod watching;
mod zoom;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, KeyBinding,
    KeyDownEvent, ParentElement as _, Render, RenderImage, Styled as _, Task, Window, actions, div,
};
use owncord_client::settings::registry;
use owncord_client::types::{
    CallStatus, CameraState, DeviceInfo, PictureSize, ScreenShare, ScreenShareProblem,
    ScreenSource, SessionId, ShareableScreen, SoundApp, SoundAppId, SoundShareProblem, SoundSource,
    UserId, VideoViews,
};
use owncord_client::{GroupValues, PeerSound, SettingGroup, SettingValue, SettingsStore};
use owncord_ui::chrome::SETTINGS_CONTEXT;
use owncord_ui::kit::Paste;
use owncord_ui::overlay::OVERLAY_CONTEXT;
use owncord_viewmodel::{CallViewChoices, ViewModels, VoiceControl};

pub use call_view::CallView;
pub use music::Music;
pub use preview::{CameraCheck, CameraPreview, PreviewPlace};
pub use share::ScreenShares;
pub use surface::Surface;
use volume::PersonVolumes;

actions!(
    call,
    [
        /// Turns the camera on, by way of its preview, or off.
        ToggleCamera,
        /// The camera's keys where its preview would open under something:
        /// off with a camera that is on, else they paste.
        CameraOffOrPaste,
        /// Shows the tile under the pointer, or the one on the stage, over
        /// the whole screen, or ends that.
        ToggleFullScreen,
    ]
);

/// The key context of the call view.
pub const CALL_CONTEXT: &str = "CallView";

/// Takes the small picture of a source.
pub type EachPreview = Box<dyn Fn(ScreenSource, Arc<RenderImage>, &mut App)>;

/// What the call view asks of the app.
pub trait CallActions: 'static {
    /// The pictures of the call.
    fn videos(&self) -> VideoViews;

    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// The cameras the OS offers now (asked off the UI thread).
    fn cameras(&self, cx: &mut App) -> Task<Vec<DeviceInfo>>;

    /// Whether this system can share its screens.
    fn can_share_screens(&self) -> bool;

    /// Where the desktop's own dialog picks what is shared, the source that
    /// opens it, another one each time; `None` where this app's picker does.
    fn desktop_picks(&self) -> Option<ScreenSource>;

    /// The screens and windows that can be shared now (asked off the UI
    /// thread).
    fn shareable_screens(
        &self,
        cx: &mut App,
    ) -> Task<Result<Vec<ShareableScreen>, ScreenShareProblem>>;

    /// Hands small pictures of `sources` to `each` as they come, none smaller
    /// than `at_least` unless its source is; the task ends with the last one,
    /// and dropping it ends that.
    fn screen_previews(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        each: EachPreview,
        cx: &mut App,
    ) -> Task<()>;

    /// Whether the user sees on their screen that those are taken: then not
    /// again and again.
    fn previews_show(&self) -> bool;

    /// Shares a screen or window in the held call, with its sound or without,
    /// or stops that.
    fn share_screen(&self, share: Option<ScreenShare>, sound: bool, cx: &mut App);

    /// The apps whose sound can be shared now (asked off the UI thread).
    fn sound_apps(&self, cx: &mut App) -> Task<Result<Vec<SoundApp>, SoundShareProblem>>;

    /// Shares the sound of an app as music in the held call, or stops that.
    fn share_music(&self, app: Option<SoundAppId>, cx: &mut App);

    /// Listens to the music `user` shares in the held call, or to nobody's.
    fn listen_to_music(&self, user: Option<UserId>, cx: &mut App);

    /// How loud a sound shared on `session`'s server plays, in percent.
    fn sound_volume(&self, session: SessionId, of: SoundSource, cx: &App) -> u16;

    /// Changes that, until the app ends.
    fn set_sound_volume(&self, session: SessionId, of: SoundSource, percent: u16, cx: &mut App);

    /// Mutes that sound on this device, or plays it again as loud as before.
    fn set_sound_muted(&self, session: SessionId, of: SoundSource, muted: bool, cx: &mut App);

    /// How this device plays the voice of somebody on `session`'s server.
    fn peer_sound(&self, session: SessionId, user: UserId, cx: &App) -> PeerSound;

    /// Changes how loud that is, in percent; a mute ends.
    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, cx: &mut App);

    /// Mutes them on this device, or plays them again as loud as before.
    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, cx: &mut App);

    /// Turns the user's camera on or off in the held call.
    fn set_camera(&self, on: bool, cx: &mut App);

    /// Tells the server whose shared screens the user watches now.
    fn set_watching(&self, users: Vec<UserId>, cx: &mut App);

    /// The user's own mute or deafen.
    fn set_voice_control(&self, control: VoiceControl, cx: &mut App);

    /// A key press in one of the call's own windows; whether it was a voice
    /// shortcut.
    fn key_down(&self, _: &KeyDownEvent, _: &mut App) -> bool {
        false
    }

    /// A key went up there, or `None` when the window lost the focus.
    fn key_up(&self, _: Option<&str>, _: &mut App) {}

    /// Leaves the call of `session`.
    fn leave(&self, session: SessionId, cx: &mut App);

    /// Opens the direct message with `user`.
    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App);

    /// Brings the main window to the front, or opens it again when it was
    /// closed to the tray.
    fn show_main_window(&self, cx: &mut App);

    /// Whether [`Self::keep_above`] works on this window: some systems have
    /// no way to ask for it. Asked once per window.
    fn can_keep_above(&self, window: &Window) -> bool;

    /// Keeps a window over the others, or no longer. Whether it did.
    fn keep_above(&self, window: &Window, on: bool) -> bool;

    /// Whether any of the window is on the shared `screen`; no where the
    /// system does not say (asked off the UI thread).
    fn window_is_on(&self, window: &Window, screen: ScreenSource, cx: &mut App) -> Task<bool>;

    /// Keeps the display on until the task is dropped.
    fn keep_display_on(&self, cx: &mut App) -> Task<()>;

    /// Moves the window with the pointer, which presses it now.
    fn start_move(&self, window: &Window);
}

/// Builds a view, once per window.
pub type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Builds the volumes of what one person shares, for in their volume menu.
pub type BuildVolumes = Rc<dyn Fn(SessionId, UserId, &mut Window, &mut App) -> AnyView>;
/// A button's handler.
pub type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;
/// Keeps a width in pixels.
pub type KeepLength = Rc<dyn Fn(u32, &mut App)>;

/// Builds a small piece of a view, each time it is drawn.
pub type Piece = Rc<dyn Fn() -> AnyElement>;

/// The parts of the call the server shell shows.
#[derive(Clone)]
pub struct CallUi {
    /// The call view, for the main pane.
    pub view: Build,
    /// The camera preview and the card of the shared screen, for above the
    /// voice panel; it draws nothing while they are closed or shown in the
    /// call view.
    pub preview: Build,
    /// The voice panel's camera button is pressed.
    pub camera: OnPress,
    /// The arrow on that button, which lists the cameras.
    pub camera_arrow: Piece,
    /// The voice panel's share button is pressed; `None` where no screen can
    /// be shared.
    pub screen: Option<OnPress>,
    /// The voice panel's music button is pressed.
    pub music: OnPress,
    /// Whose music the user listens to, for in the voice panel; it draws
    /// nothing while they listen to nobody.
    pub listening: Build,
    /// The pickers of what to share, for over the whole window; it draws
    /// nothing while both are closed.
    pub picker: Build,
    /// The screen the user watches while the main pane shows something else,
    /// for over the whole window; it draws nothing without one.
    pub mini: Build,
    /// How loud what a person shares plays, for in their volume menu; it
    /// draws nothing while they share no sound in the user's call.
    pub volumes: BuildVolumes,
    /// Keeps the width of the chat beside the call, in pixels.
    pub keep_width: KeepLength,
    /// Keeps the height of the panel of a DM's call, in pixels; 0 is its own.
    pub keep_dm_height: KeepLength,
}

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    // Somewhere in the settings or a dialog. Said this way it goes before the
    // binding for everywhere, whatever in there has the keyboard.
    let covered = format!("!(!({SETTINGS_CONTEXT} || {OVERLAY_CONTEXT}))");
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-v", ToggleCamera, None),
        // The preview would open under them.
        KeyBinding::new("ctrl-shift-v", CameraOffOrPaste, Some(&covered)),
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
}

/// Pastes where the keyboard is, once the window is done with the key press
/// that asked for it.
fn paste(cx: &mut App) {
    cx.defer(|cx| cx.dispatch_action(&Paste));
}

/// Starts the call's screens: they follow the settings, and the server
/// learns whose screens are watched.
pub fn init(models: &Entity<ViewModels>, actions: Rc<dyn CallActions>, cx: &mut App) -> CallUi {
    bind_keys(cx);
    surface::awake::init(Rc::clone(&actions), cx);
    follow_choices(&actions.store(), models, cx);
    follow_watching(models, Rc::clone(&actions), cx);
    let store = actions.store();
    let preview = cx.new(|cx| CameraPreview::new(models.clone(), Rc::clone(&actions), cx));
    let shares = cx.new(|cx| ScreenShares::new(models.clone(), Rc::clone(&actions), cx));
    let music = cx.new(|cx| Music::new(models.clone(), Rc::clone(&actions), cx));
    let own = Own {
        preview: preview.clone(),
        shares: shares.clone(),
        music: music.clone(),
    };
    popout::init(models, &actions, &own, cx);
    {
        // Above the button that is on the screen.
        let (models, preview) = (models.clone(), preview.clone());
        cx.on_action(move |_: &ToggleCamera, cx| {
            let m = models.read(cx);
            if !m.voice.read(cx).held() {
                // Outside a call the keys paste, which here is plain text.
                return paste(cx);
            }
            let place = if m.call_grid.read(cx).out() {
                PreviewPlace::CallWindow
            } else if m.call_open(cx) {
                PreviewPlace::CallView
            } else {
                PreviewPlace::Panel
            };
            preview.update(cx, |p, cx| p.press(place, cx));
        });
    }
    {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        cx.on_action(move |_: &CameraOffOrPaste, cx| {
            if camera_on(&models, cx) {
                actions.set_camera(false, cx);
            } else {
                paste(cx);
            }
        });
    }
    let view =
        {
            let (models, actions) = (models.clone(), Rc::clone(&actions));
            let own = own.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let (models, actions, own) = (models.clone(), Rc::clone(&actions), own.clone());
                AnyView::from(cx.new(|cx| {
                    CallView::new(models, actions, own, PreviewPlace::CallView, window, cx)
                }))
            })
        };
    let screen = actions.can_share_screens().then(|| {
        let shares = shares.clone();
        Rc::new(move |window: &mut Window, cx: &mut App| {
            shares.update(cx, |s, cx| s.press(PreviewPlace::Panel, window, cx));
        }) as OnPress
    });
    let arrow = preview.clone();
    let mini = (models.clone(), actions);
    let shared = (models.clone(), music.clone());
    let (slots, pickers) = (own.clone(), own);
    let (press_music, bar) = (music.clone(), music);
    CallUi {
        view,
        preview: Rc::new(move |window, cx| {
            above_buttons(&slots, PreviewPlace::Panel, window, cx).into()
        }),
        camera: Rc::new(move |_, cx| {
            preview.update(cx, |p, cx| p.press(PreviewPlace::Panel, cx));
        }),
        camera_arrow: Rc::new(move || preview::camera_arrow(&arrow)),
        screen,
        music: Rc::new(move |window, cx| {
            press_music.update(cx, |m, cx| m.press(window, cx));
        }),
        listening: Rc::new(move |_, cx| music::ListeningBar::new(&bar, cx).into()),
        picker: Rc::new(move |window, cx| Pickers::new(&pickers, window, cx).into()),
        mini: Rc::new(move |window, cx| {
            mini::MiniPlayer::new(&mini.0, Rc::clone(&mini.1), window, cx).into()
        }),
        volumes: Rc::new(move |session, user, window, cx| {
            PersonVolumes::new(&shared.0, &shared.1, (session, user), window, cx).into()
        }),
        keep_width: keep_length(&store, registry::CALL_CHAT_WIDTH),
        keep_dm_height: keep_length(&store, registry::DM_CALL_HEIGHT),
    }
}

/// Keeps a length as the setting `key`.
fn keep_length(store: &Arc<SettingsStore>, key: &'static str) -> KeepLength {
    let store = Arc::clone(store);
    Rc::new(move |length, _| {
        // The registry holds it to what it takes.
        store.set(key, SettingValue::Int(i64::from(length))).ok();
    })
}

/// What the user sends into the call themselves: one of each for the app,
/// which every window with a call draws.
#[derive(Clone)]
pub(crate) struct Own {
    pub(crate) preview: Entity<CameraPreview>,
    pub(crate) shares: Entity<ScreenShares>,
    pub(crate) music: Entity<Music>,
}

/// Where a window draws the pickers of what to share: over everything in it.
pub(crate) struct Pickers {
    screen: Entity<share::PickerSlot>,
    music: Entity<music::PickerSlot>,
}

impl Pickers {
    /// Those of `window`.
    pub(crate) fn new(own: &Own, window: &Window, cx: &mut App) -> Entity<Self> {
        let screen = share::PickerSlot::new(&own.shares, window, cx);
        let music = music::PickerSlot::new(&own.music, window, cx);
        cx.new(|_| Self { screen, music })
    }
}

impl Render for Pickers {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .child(self.screen.clone())
            .child(self.music.clone())
    }
}

/// The camera preview and the share card of `place`.
pub(crate) fn above_buttons(
    Own {
        preview, shares, ..
    }: &Own,
    place: PreviewPlace,
    window: &Window,
    cx: &mut App,
) -> Entity<share::AboveButtons> {
    let preview = preview::PreviewSlot::new(preview.clone(), place, window, cx);
    let card = share::CardSlot::new(shares, place, cx);
    cx.new(|_| share::AboveButtons { preview, card })
}

/// The View menu's choices as the voice settings have them.
fn choices(values: &GroupValues) -> CallViewChoices {
    CallViewChoices {
        people: values.bool(registry::CALL_PEOPLE),
        self_camera: values.bool(registry::CALL_SELF_CAMERA),
        strip: values.bool(registry::CALL_STRIP),
        chat: values.bool(registry::CALL_CHAT),
        chat_width: u32::try_from(values.int(registry::CALL_CHAT_WIDTH)).unwrap_or(0),
        dm_height: u32::try_from(values.int(registry::DM_CALL_HEIGHT)).unwrap_or(0),
        auto_play: values.bool(registry::AUTO_PLAY_CAMERAS),
        mirror: values.bool(registry::MIRROR_CAMERA),
    }
}

/// Keeps the call grid's choices as the settings have them.
fn follow_choices(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::Voice);
    let first = choices(&rx.borrow());
    models.update(cx, |m, cx| m.set_call_choices(first, cx));
    let models = models.downgrade();
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            let now = choices(&rx.borrow_and_update());
            let gone = models.update(cx, |m, cx| m.set_call_choices(now, cx));
            if gone.is_err() {
                return;
            }
        }
    })
    .detach();
}

/// Sends the server the watched screens whenever they or the call change.
fn follow_watching(models: &Entity<ViewModels>, actions: Rc<dyn CallActions>, cx: &mut App) {
    let m = models.read(cx);
    let (grid, voice) = (m.call_grid.clone(), m.voice.clone());
    let told = Rc::new(RefCell::new((None, Vec::new())));
    let tell = {
        let (grid, voice) = (grid.downgrade(), voice.downgrade());
        move |cx: &mut App| {
            let (Some(grid), Some(voice)) = (grid.upgrade(), voice.upgrade()) else {
                return;
            };
            // For every join the server starts with nobody watched, also
            // for one that goes on with a call that was lost.
            let CallStatus::Held { owner, .. } = voice.read(cx).status() else {
                return;
            };
            if grid.read(cx).place() != voice.read(cx).place() {
                return; // The grid still has the call before this one.
            }
            let now = (Some(*owner), grid.read(cx).watched());
            let before = told.replace(now.clone());
            let nothing = now.1.is_empty() && (before.0 != now.0 || before.1.is_empty());
            if now != before && !nothing {
                actions.set_watching(now.1, cx);
            }
        }
    };
    let again = tell.clone();
    cx.observe(&grid, move |_, cx| tell(cx)).detach();
    cx.observe(&voice, move |_, cx| again(cx)).detach();
}

/// Flips one of the View menu's choices, which is kept.
pub(crate) fn set_choice(actions: &Rc<dyn CallActions>, key: &'static str, on: bool) {
    // The key is one of the registry's and takes a bool, so it is taken.
    actions.store().set(key, SettingValue::Bool(on)).ok();
}

/// Whether the user's camera is on or going on.
pub(crate) fn camera_on(models: &Entity<ViewModels>, cx: &App) -> bool {
    models.read(cx).voice.read(cx).camera() != CameraState::Off
}
