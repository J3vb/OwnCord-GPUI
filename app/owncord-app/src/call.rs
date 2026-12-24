//! `CallActions` over `ClientHandle`, and the call's parts for the server
//! shell: the two features do not know each other.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::{CallParts, ChatActions as _};
use feat_voice_ui::{CallActions, EachPreview};
use gpui::KeyDownEvent;
use gpui::{App, Entity, RenderImage, Task, Window};
use owncord_bridge::spawn_tokio;
use owncord_client::platform::{DISPLAY_NAME, DisplayOn, native_window, window_is_on};
use owncord_client::types::{
    DeviceInfo, DeviceKind, PeerVolume, PictureSize, ScreenShare, ScreenShareProblem, ScreenSource,
    SessionId, ShareableScreen, SharedSound, SoundApp, SoundAppId, SoundShareProblem, SoundSource,
    SoundTarget, UserId, VideoViews,
};
use owncord_client::{ClientHandle, PeerSound, SettingsStore};
use owncord_ui::{Key, Text};
use owncord_viewmodel::{ViewModels, VoiceControl};

use crate::chat::ClientChat;
use crate::device_names::told_apart;
use crate::platform::native;

/// Whether this client can share a screen of the system it runs on.
pub(crate) const CAN_SHARE_SCREENS: bool = cfg!(any(windows, target_os = "linux"));

/// The production call actions; what the shell does too goes through its
/// own actions.
pub struct ClientCall(pub ClientHandle, pub ClientChat);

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
            let mut all = told_apart(client.audio_devices());
            all.retain(|d| d.kind == DeviceKind::Camera);
            all
        })
    }

    fn can_share_screens(&self) -> bool {
        CAN_SHARE_SCREENS
    }

    fn desktop_picks(&self) -> Option<ScreenSource> {
        self.0.desktop_picks_screen()
    }

    fn shareable_screens(
        &self,
        cx: &mut App,
    ) -> Task<Result<Vec<ShareableScreen>, ScreenShareProblem>> {
        let client = self.0.clone();
        (cx.background_executor()).spawn(async move { client.shareable_screens() })
    }

    fn screen_previews(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        each: EachPreview,
        cx: &mut App,
    ) -> Task<()> {
        let client = self.0.clone();
        let (send, mut taken) = tokio::sync::mpsc::channel(4);
        cx.background_executor()
            .spawn(async move {
                let mut each = |at: usize, frame| {
                    sources.get(at).is_none_or(|s| {
                        let image = Arc::new(RenderImage::new(vec![frame]));
                        // Off the UI thread, and it ends when nobody takes them.
                        send.blocking_send((*s, image)).is_ok()
                    })
                };
                let wanted = || !send.is_closed();
                let read = client.screen_previews(&sources, at_least, &mut each, &wanted);
                if let Err(problem) = read {
                    tracing::warn!(?problem, "no pictures of the screens and windows");
                }
            })
            .detach();
        cx.spawn(async move |cx| {
            while let Some((source, image)) = taken.recv().await {
                cx.update(|cx| each(source, image, cx));
            }
        })
    }

    fn previews_show(&self) -> bool {
        self.0.screen_previews_show()
    }

    fn share_screen(&self, share: Option<ScreenShare>, sound: bool, _: &mut App) {
        self.0.share_screen(share, sound);
    }

    fn sound_apps(&self, cx: &mut App) -> Task<Result<Vec<SoundApp>, SoundShareProblem>> {
        let client = self.0.clone();
        (cx.background_executor()).spawn(async move { client.sound_apps() })
    }

    fn share_music(&self, app: Option<SoundAppId>, _: &mut App) {
        (self.0).share_sound(SharedSound::Music, app.map(SoundTarget::App));
    }

    fn listen_to_music(&self, user: Option<UserId>, _: &mut App) {
        self.0.listen_to_music(user);
    }

    fn sound_volume(&self, session: SessionId, of: SoundSource, _: &App) -> u16 {
        self.0.shared_sound(session, of).heard().percent()
    }

    fn set_sound_volume(&self, session: SessionId, of: SoundSource, percent: u16, _: &mut App) {
        let volume = PeerVolume::new(percent);
        (self.0).set_shared_sound(session, of, volume.into());
    }

    fn set_sound_muted(&self, session: SessionId, of: SoundSource, muted: bool, _: &mut App) {
        self.0.set_shared_sound_muted(session, of, muted);
    }

    fn peer_sound(&self, session: SessionId, user: UserId, cx: &App) -> PeerSound {
        self.1.peer_sound(session, user, cx)
    }

    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, cx: &mut App) {
        self.1.set_peer_volume(session, user, percent, cx);
    }

    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, cx: &mut App) {
        self.1.set_peer_muted(session, user, muted, cx);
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

    fn show_main_window(&self, cx: &mut App) {
        crate::platform::bring_forward(cx);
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

    fn window_is_on(&self, window: &Window, screen: ScreenSource, cx: &mut App) -> Task<bool> {
        let Some(window) = native(window) else {
            return Task::ready(false);
        };
        (cx.background_executor()).spawn(async move { window_is_on(window, screen) })
    }

    fn keep_display_on(&self, cx: &mut App) -> Task<()> {
        let reason = Text::new(Key::CallShowsPictures).resolve();
        let asked = spawn_tokio(
            cx,
            async move { DisplayOn::ask(DISPLAY_NAME, &reason).await },
        );
        cx.spawn(async move |_| {
            let _hold = asked.await;
            std::future::pending::<()>().await;
        })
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
        screen: ui.screen,
        music: ui.music,
        listening: ui.listening,
        picker: ui.picker,
        mini: ui.mini,
        volumes: ui.volumes,
        keep_width: ui.keep_width,
        keep_dm_height: ui.keep_dm_height,
    }
}
