//! What keeps the call grid and the server in step with the settings and the
//! screens: the View menu's choices and whose screens are watched.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, Entity};
use owncord_client::settings::registry;
use owncord_client::types::{CallStatus, CameraState};
use owncord_client::{GroupValues, SettingGroup, SettingValue, SettingsStore};
use owncord_viewmodel::{CallViewChoices, ViewModels};

use crate::actions::CallActions;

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
pub(crate) fn follow_choices(store: &SettingsStore, models: &Entity<ViewModels>, cx: &mut App) {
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
pub(crate) fn follow_watching(
    models: &Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    cx: &mut App,
) {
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
