//! `SettingsActions` over `ClientHandle`.

use std::sync::Arc;

use feat_settings::SettingsActions;
use gpui::{App, SharedString, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::types::{DeviceInfo, SessionId};
use owncord_client::{ClientError, ClientHandle, ProfileChanges, ProfileEditError, SettingsStore};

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

    fn version(&self) -> SharedString {
        SharedString::new_static(env!("CARGO_PKG_VERSION"))
    }
}
