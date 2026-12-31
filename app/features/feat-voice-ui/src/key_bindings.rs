//! The call's GPUI key actions and the keys they are bound to.

use std::rc::Rc;

use gpui::{Action as _, App, Context, Entity, KeyBinding, Window, actions};
use owncord_client::SettingsStore;
use owncord_client::keybinds::{KeyAction, KeyCombo, Keys};
use owncord_client::platform::global_keys::KeyCode;
use owncord_ui::chrome::SETTINGS_CONTEXT;
use owncord_ui::kit::Paste;
use owncord_ui::overlay::OVERLAY_CONTEXT;
use owncord_ui::rebind::{self, binding};
use owncord_viewmodel::ViewModels;

use crate::share::ScreenShares;
use crate::{CallActions, CameraPreview, PreviewPlace, camera_on, popout};

actions!(
    call,
    [
        /// Turns the camera on, by way of its preview, or off.
        ToggleCamera,
        /// The camera's keys where its preview would open under something:
        /// off with a camera that is on, else they paste.
        CameraOffOrPaste,
        /// Shares a screen, by way of the picker, or stops.
        ToggleScreenShare,
        /// The screen share key where the picker would open under
        /// something: it only stops.
        ScreenShareOff,
        /// Opens the picker, unless a screen is shared: for the notice of a
        /// share that was lost with the connection.
        ShareAgain,
        /// Shows the tile under the pointer, or the one on the stage, over
        /// the whole screen, or ends that.
        ToggleFullScreen,
    ]
);

/// The key context of the call view.
pub const CALL_CONTEXT: &str = "CallView";

/// The bindings of the keys the user picks for a call.
fn user_bindings(keys: &Keys, cx: &App) -> Vec<KeyBinding> {
    // Somewhere in the settings or a dialog. Said this way it goes before the
    // binding for everywhere, whatever in there has the keyboard.
    let covered = format!("!(!({SETTINGS_CONTEXT} || {OVERLAY_CONTEXT}))");
    let covered = Some(covered.as_str());
    let key = |action| keys.of(action).map(KeyCombo::keystroke);
    let camera = key(KeyAction::Camera);
    let share = key(KeyAction::ScreenShare);
    let camera = camera.as_deref().map(|k| {
        [
            binding(k, ToggleCamera, None, cx),
            // The preview would open under them.
            binding(k, CameraOffOrPaste, covered, cx),
        ]
    });
    let share = share.as_deref().map(|k| {
        [
            binding(k, ToggleScreenShare, None, cx),
            // So would the picker.
            binding(k, ScreenShareOff, covered, cx),
        ]
    });
    camera
        .into_iter()
        .chain(share)
        .flatten()
        .flatten()
        .collect()
}

/// Binds the keys the user picks as they are now.
pub fn rebind(keys: &Keys, cx: &mut App) {
    let names = [
        ToggleCamera.name(),
        CameraOffOrPaste.name(),
        ToggleScreenShare.name(),
        ScreenShareOff.name(),
    ];
    let bindings = user_bindings(keys, cx);
    rebind::rebind(&names, bindings, cx);
}

/// Registers the bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("f", ToggleFullScreen, Some(CALL_CONTEXT)),
        KeyBinding::new("f", ToggleFullScreen, Some(popout::POP_OUT_CONTEXT)),
    ]);
    let picked = user_bindings(&Keys::load(&SettingsStore::new()), cx);
    cx.bind_keys(picked);
}

/// The camera and screen share keys.
pub(crate) fn handle(
    models: &Entity<ViewModels>,
    actions: &Rc<dyn CallActions>,
    preview: &Entity<CameraPreview>,
    shares: &Entity<ScreenShares>,
    cx: &mut App,
) {
    {
        // Above the button that is on the screen.
        let (models, preview, actions) = (models.clone(), preview.clone(), Rc::clone(actions));
        cx.on_action(move |_: &ToggleCamera, cx| {
            let m = models.read(cx);
            if !m.voice.read(cx).held() {
                return paste_if_its_keys(actions.as_ref(), cx);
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
        let (models, actions) = (models.clone(), Rc::clone(actions));
        cx.on_action(move |_: &CameraOffOrPaste, cx| {
            if camera_on(&models, cx) {
                actions.set_camera(false, cx);
            } else {
                paste_if_its_keys(actions.as_ref(), cx);
            }
        });
    }
    if !actions.can_share_screens() {
        return;
    }
    let toggled = shares.clone();
    cx.on_action(move |_: &ToggleScreenShare, cx| {
        let shares = toggled.clone();
        // The window is busy with the key press.
        cx.defer(move |cx| in_active_window(&shares, ScreenShares::toggle, cx));
    });
    let again = shares.clone();
    cx.on_action(move |_: &ShareAgain, cx| {
        let shares = again.clone();
        // The window is busy with the click.
        cx.defer(move |cx| in_active_window(&shares, ScreenShares::pick_again, cx));
    });
    let stopped = shares.clone();
    cx.on_action(move |_: &ScreenShareOff, cx| {
        stopped.update(cx, |s, cx| s.stop_if_on(cx));
    });
}

fn in_active_window(
    shares: &Entity<ScreenShares>,
    run: fn(&mut ScreenShares, &mut Window, &mut Context<ScreenShares>),
    cx: &mut App,
) {
    let Some(window) = cx.active_window() else {
        return;
    };
    window
        .update(cx, |_, window, cx| {
            shares.update(cx, |s, cx| run(s, window, cx));
        })
        .ok();
}

/// Outside a call, or with nothing to turn off, Ctrl+Shift+V pastes, which
/// here is plain text; another camera key does nothing then.
fn paste_if_its_keys(actions: &dyn CallActions, cx: &mut App) {
    let camera = Keys::load(&actions.store()).of(KeyAction::Camera);
    let pasting = KeyCode::from_key_name("v").map(KeyCombo::ctrl_shift);
    if camera == pasting {
        paste(cx);
    }
}

/// Pastes where the keyboard is, once the window is done with the key press
/// that asked for it.
fn paste(cx: &mut App) {
    cx.defer(|cx| cx.dispatch_action(&Paste));
}
