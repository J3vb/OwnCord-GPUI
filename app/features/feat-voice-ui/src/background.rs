//! The camera while the app is in the background on a phone: the system gives
//! it no pictures there, so it goes off, and on again when the user is back.
//! Port of `Client/src/features/voice/backgroundCamera.ts` of J3vb/OwnCord
//! (AGPL-3.0).

use std::rc::Rc;

use gpui::{App, AppContext as _, AppLifecyclePhase, Context, Entity, Subscription};
use owncord_client::types::{CallStatus, ChannelId, SessionId};
use owncord_viewmodel::ViewModels;

use crate::actions::CallActions;
use crate::follow::camera_on;

/// Turns the camera off while the app is in the background.
pub struct CameraAway {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    /// The call the camera goes on in again. It stays while that call is
    /// joined again after a lost connection.
    back: Option<(SessionId, ChannelId)>,
    /// The user sees the app.
    shown: bool,
    _subscription: Subscription,
}

impl CameraAway {
    /// One that knows of no background yet.
    pub fn new(
        models: &Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let voice = models.read(cx).voice.clone();
        Self {
            models: models.clone(),
            actions,
            back: None,
            shown: true,
            _subscription: cx.observe(&voice, |this, _, cx| this.settle(cx)),
        }
    }

    /// Follows the app as the system shows and hides it. Only a phone does.
    pub(crate) fn start(models: &Entity<ViewModels>, actions: &Rc<dyn CallActions>, cx: &mut App) {
        let away = cx.new(|cx| Self::new(models, Rc::clone(actions), cx));
        cx.on_app_lifecycle(move |phase, cx| away.update(cx, |a, cx| a.phase(phase, cx)))
            .detach();
    }

    /// The app is now in `phase`. A question of the system or a look at the
    /// other apps only makes it inactive, which changes nothing.
    pub fn phase(&mut self, phase: AppLifecyclePhase, cx: &mut App) {
        match phase {
            AppLifecyclePhase::Background => {
                self.shown = false;
                self.settle(cx);
            }
            AppLifecyclePhase::Foreground | AppLifecyclePhase::Active => {
                self.shown = true;
                self.settle(cx);
            }
            _ => {}
        }
    }

    /// Turns the camera off while the user does not see the app, also one that
    /// went on only now, and on again once they do and the call is there.
    fn settle(&mut self, cx: &mut App) {
        let voice = self.models.read(cx).voice.read(cx);
        if self.back != voice.place() {
            // Left, or moved to another call: nobody asked for a camera there.
            self.back = None;
        }
        let place = voice.place();
        let held = matches!(voice.status(), CallStatus::Held { .. });
        if !self.shown {
            // The engine may still call one on that was turned off here.
            if self.back.is_none() && place.is_some() && camera_on(&self.models, cx) {
                self.back = place;
                self.actions.set_camera(false, cx);
            }
        } else if held && self.back.take().is_some() {
            self.actions.set_camera(true, cx);
        }
    }
}
