//! `CallActions` over `ClientHandle`, and the call's parts for the server
//! shell: the two features do not know each other.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::{CallParts, ChatActions as _};
use feat_voice_ui::CallActions;
use gpui::KeyDownEvent;
use gpui::{App, Entity, Task, Window};
use owncord_client::platform::native_window;
use owncord_client::types::{DeviceInfo, DeviceKind, SessionId, UserId, VideoViews};
use owncord_client::{ClientHandle, SettingsStore};
use owncord_viewmodel::{ViewModels, VoiceControl};

use crate::chat::ClientChat;
use crate::platform::native;

/// The production call actions; what the shell does too goes through its
/// own actions.
struct ClientCall(ClientHandle, ClientChat);

impl CallActions for ClientCall {
    fn videos(&self) -> VideoViews {
        self.0.video()
    }

    fn store(&self) -> Arc<SettingsStore> {
        self.0.settings()
    }

    fn cameras(&self, cx: &mut App) -> Task<Vec<DeviceInfo>> {
        let client = self.0.clone();
        cx.background_executor().spawn(async move {
            let mut all = client.audio_devices();
            all.retain(|d| d.kind == DeviceKind::Camera);
            all
        })
    }

    fn set_camera(&self, on: bool, _: &mut App) {
        self.0.set_voice_camera(on);
    }

    fn set_watching(&self, users: Vec<UserId>, _: &mut App) {
        self.0.set_voice_watching(users);
    }

    fn set_voice_control(&self, control: VoiceControl, cx: &mut App) {
        self.1.set_voice_control(control, cx);
    }

    fn key_down(&self, event: &KeyDownEvent, cx: &mut App) -> bool {
        crate::voice_keys::key_down(event, cx)
    }

    fn key_up(&self, key: Option<&str>, cx: &mut App) {
        crate::voice_keys::key_up(key, cx);
    }

    fn leave(&self, session: SessionId, cx: &mut App) {
        self.1.leave_voice(session, cx);
    }

    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App) {
        self.1.open_dm(session, user, cx);
    }

    fn can_keep_above(&self, window: &Window) -> bool {
        native(window).is_some_and(native_window::can_keep_above)
    }

    fn keep_above(&self, window: &Window, on: bool) -> bool {
        let Some(window) = native(window) else {
            return false;
        };
        match native_window::keep_above(window, on) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "a window was not kept above");
                false
            }
        }
    }

    fn start_move(&self, window: &Window) {
        // GPUI starts no window move on Windows.
        #[cfg(windows)]
        if let Some(window) = native(window)
            && let Err(e) = native_window::start_move(window)
        {
            tracing::warn!(error = %e, "a window was not moved");
        }
        #[cfg(not(windows))]
        window.start_window_move();
    }
}

/// The call's parts for the server shell.
pub fn parts(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    chat: ClientChat,
    cx: &mut App,
) -> CallParts {
    let ui = feat_voice_ui::init(models, Rc::new(ClientCall(client.clone(), chat)), cx);
    CallParts {
        view: ui.view,
        preview: ui.preview,
        camera: ui.camera,
        camera_arrow: ui.camera_arrow,
        keep_width: ui.keep_width,
    }
}
