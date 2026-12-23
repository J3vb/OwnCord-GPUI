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
pub mod popout;
pub mod preview;
pub mod surface;
pub mod tile;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Entity, KeyBinding, KeyDownEvent, Task, Window,
    actions,
};
use owncord_client::settings::registry;
use owncord_client::types::{CallStatus, CameraState, DeviceInfo, SessionId, UserId, VideoViews};
use owncord_client::{GroupValues, SettingGroup, SettingValue, SettingsStore};
use owncord_ui::kit::Paste;
use owncord_viewmodel::{CallViewChoices, ViewModels, VoiceControl};

pub use call_view::CallView;
pub use preview::{CameraCheck, CameraPreview, PreviewPlace};
pub use surface::Surface;

actions!(
    call,
    [
        /// Turns the camera on, by way of its preview, or off.
        ToggleCamera,
        /// Shows the tile under the pointer, or the one on the stage, over
        /// the whole screen, or ends that.
        ToggleFullScreen,
    ]
);

/// The key context of the call view.
pub const CALL_CONTEXT: &str = "CallView";

/// What the call view asks of the app.
pub trait CallActions: 'static {
    /// The pictures of the call.
    fn videos(&self) -> VideoViews;

    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// The cameras the OS offers now (asked off the UI thread).
    fn cameras(&self, cx: &mut App) -> Task<Vec<DeviceInfo>>;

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

    /// Whether [`Self::keep_above`] works on this window: some systems have
    /// no way to ask for it. Asked once per window.
    fn can_keep_above(&self, window: &Window) -> bool;

    /// Keeps a window over the others, or no longer. Whether it did.
    fn keep_above(&self, window: &Window, on: bool) -> bool;

    /// Moves the window with the pointer, which presses it now.
    fn start_move(&self, window: &Window);
}

/// Builds a view, once per window.
pub type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// A button's handler.
pub type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;
/// Keeps a width in pixels.
pub type KeepWidth = Rc<dyn Fn(u32, &mut App)>;

/// Builds a small piece of a view, each time it is drawn.
pub type Piece = Rc<dyn Fn() -> AnyElement>;

/// The parts of the call the server shell shows.
#[derive(Clone)]
pub struct CallUi {
    /// The call view, for the main pane.
    pub view: Build,
    /// The camera preview, for above the voice panel; it draws nothing
    /// while it is closed or shown in the call view.
    pub preview: Build,
    /// The voice panel's camera button is pressed.
    pub camera: OnPress,
    /// The arrow on that button, which lists the cameras.
    pub camera_arrow: Piece,
    /// Keeps the width of the chat beside the call, in pixels.
    pub keep_width: KeepWidth,
}

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-shift-v", ToggleCamera, None),
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
}

/// Starts the call's screens: they follow the settings, and the server
/// learns whose screens are watched.
pub fn init(models: &Entity<ViewModels>, actions: Rc<dyn CallActions>, cx: &mut App) -> CallUi {
    bind_keys(cx);
    follow_choices(&actions.store(), models, cx);
    follow_watching(models, Rc::clone(&actions), cx);
    let store = actions.store();
    let preview = cx.new(|cx| CameraPreview::new(models.clone(), Rc::clone(&actions), cx));
    popout::init(models, &actions, &preview, cx);
    {
        // Above the button that is on the screen.
        let (models, preview) = (models.clone(), preview.clone());
        cx.on_action(move |_: &ToggleCamera, cx| {
            let m = models.read(cx);
            if !m.voice.read(cx).held() {
                // Outside a call the keys paste, which here is plain text.
                // Later: the window is busy with this key press.
                cx.defer(|cx| cx.dispatch_action(&Paste));
                return;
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
    let view = {
        let (models, actions, preview) = (models.clone(), Rc::clone(&actions), preview.clone());
        Rc::new(move |window: &mut Window, cx: &mut App| {
            let (models, actions, preview) = (models.clone(), Rc::clone(&actions), preview.clone());
            AnyView::from(cx.new(|cx| {
                CallView::new(models, actions, preview, PreviewPlace::CallView, window, cx)
            }))
        })
    };
    let slot = preview.clone();
    let arrow = preview.clone();
    CallUi {
        view,
        preview: Rc::new(move |window, cx| {
            preview::PreviewSlot::new(slot.clone(), PreviewPlace::Panel, window, cx).into()
        }),
        camera: Rc::new(move |_, cx| {
            preview.update(cx, |p, cx| p.press(PreviewPlace::Panel, cx));
        }),
        camera_arrow: Rc::new(move || preview::camera_arrow(&arrow)),
        keep_width: Rc::new(move |width, _| {
            // The registry holds it to what it takes.
            store
                .set(
                    registry::CALL_CHAT_WIDTH,
                    SettingValue::Int(i64::from(width)),
                )
                .ok();
        }),
    }
}

/// The View menu's choices as the voice settings have them.
fn choices(values: &GroupValues) -> CallViewChoices {
    CallViewChoices {
        people: values.bool(registry::CALL_PEOPLE),
        self_camera: values.bool(registry::CALL_SELF_CAMERA),
        strip: values.bool(registry::CALL_STRIP),
        chat: values.bool(registry::CALL_CHAT),
        chat_width: u32::try_from(values.int(registry::CALL_CHAT_WIDTH)).unwrap_or(0),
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
