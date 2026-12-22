//! `SettingsActions` over `ClientHandle`.

use std::sync::Arc;
use std::time::Duration;

use feat_connect::ConnectBackend as _;
use feat_settings::SettingsActions;
use gpui::{App, SharedString, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::sounds::AppSound;
use owncord_client::types::{DeviceInfo, SessionId, UserId};
use owncord_client::{
    ClientError, ClientHandle, DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError,
    SettingsStore, platform,
};
use owncord_ui::import_card::{ImportDone, ImportServer};

use crate::connect_backend::ClientConnect;

/// The production settings actions: values go to the client's store; Log
/// out goes through the sign-in backend, which owns the saved sign-ins.
pub struct ClientSettings(pub ClientHandle, pub ClientConnect);

impl SettingsActions for ClientSettings {
    fn store(&self) -> Arc<SettingsStore> {
        self.0.settings()
    }

    fn audio_devices(&self, cx: &mut App) -> Task<Vec<DeviceInfo>> {
        let client = self.0.clone();
        cx.background_executor()
            .spawn(async move { client.audio_devices() })
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        self.1.log_out(session, cx);
    }

    fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
        cx: &mut App,
    ) -> Task<Result<(), ProfileEditError>> {
        let client = self.0.clone();
        let task = spawn_tokio(
            cx,
            async move { client.update_profile(session, changes).await },
        );
        cx.background_executor().spawn(async move {
            task.await
                .unwrap_or(Err(ProfileEditError::Client(ClientError::NoSession)))
        })
    }

    fn dm_privacy(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        let client = self.0.clone();
        privacy_task(cx, async move { client.dm_privacy(session).await })
    }

    fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        let client = self.0.clone();
        privacy_task(
            cx,
            async move { client.set_dm_privacy(session, value).await },
        )
    }

    fn blocked_users(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> Task<Result<Vec<UserId>, PrivacyError>> {
        let client = self.0.clone();
        privacy_task(cx, async move { client.blocked_users(session).await })
    }

    fn unblock(
        &self,
        session: SessionId,
        user: UserId,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>> {
        let client = self.0.clone();
        privacy_task(cx, async move { client.unblock(session, user).await })
    }

    fn notifications_allowed(&self, cx: &mut App) -> Task<Option<bool>> {
        cx.background_executor()
            .spawn(async { platform::notifications_allowed() })
    }

    fn open_notification_settings(&self, cx: &mut App) {
        cx.open_url(platform::NOTIFICATION_SETTINGS_URL);
    }

    fn play_sound(&self, sound: AppSound, cx: &mut App) -> Option<(u64, Duration)> {
        crate::sounds::preview(sound, cx)
    }

    fn stop_sound(&self, id: u64, cx: &mut App) {
        crate::sounds::stop(id, cx);
    }

    fn import_offer(&self, cx: &mut App) -> Task<Vec<ImportServer>> {
        self.1.import_offer(cx)
    }

    fn import_now(&self, cx: &mut App) -> Option<ImportDone> {
        self.1.import_now(cx)
    }

    fn clear_image_cache(&self, cx: &mut App) -> Task<bool> {
        self.1.clear_image_cache(cx)
    }

    fn version(&self) -> SharedString {
        SharedString::new_static(env!("CARGO_PKG_VERSION"))
    }
}

/// Runs a privacy call on the client's runtime; a runtime that is gone
/// answers as a lost session.
fn privacy_task<T: Send + 'static>(
    cx: &App,
    call: impl std::future::Future<Output = Result<T, PrivacyError>> + Send + 'static,
) -> Task<Result<T, PrivacyError>> {
    let task = spawn_tokio(cx, call);
    cx.background_executor().spawn(async move {
        task.await
            .unwrap_or(Err(PrivacyError::Client(ClientError::NoSession)))
    })
}
