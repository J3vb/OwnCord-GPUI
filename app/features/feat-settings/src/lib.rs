//! `feat-settings` (L5): the settings window (`docs/design.md` UI-15), drawn
//! over the app while the navigator has it open. Its pages render from the
//! settings registry (`owncord_client::settings::registry`) and change
//! values through the client's `SettingsStore`; a change applies at once.
//!
//! Tabs appear only once their page works (no dead UI).

pub mod actions;
pub mod advanced;
pub mod keybinds;
pub mod notifications;
mod notify_lists;
pub mod pages;
pub mod privacy;
pub mod profile;
pub mod window;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Entity, SharedString, Task};
use owncord_client::sounds::AppSound;
use owncord_client::types::{DeviceInfo, SessionId, UserId};
use owncord_client::{DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError, SettingsStore};
use owncord_ui::DestinationRegistry;
use owncord_ui::import_card::{ImportDone, ImportServer};
use owncord_viewmodel::{RouteKind, ViewModels};

pub use window::SettingsWindow;

/// What the settings window asks of the app.
pub trait SettingsActions: 'static {
    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// The audio devices the OS offers now (asked off the UI thread).
    fn audio_devices(&self, cx: &mut App) -> Task<Vec<DeviceInfo>>;

    /// Logs out of `session` after the user confirmed (UI-17).
    fn log_out(&self, session: SessionId, cx: &mut App);

    /// Saves the changed profile fields of the user signed in on
    /// `session`.
    fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
        cx: &mut App,
    ) -> Task<Result<(), ProfileEditError>>;

    /// Who may start a direct message with the user on `session`.
    fn dm_privacy(&self, session: SessionId, cx: &mut App)
    -> Task<Result<DmPrivacy, PrivacyError>>;

    /// Sets them; answers with what the server stored.
    fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>>;

    /// The users the user on `session` has blocked.
    fn blocked_users(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> Task<Result<Vec<UserId>, PrivacyError>>;

    /// Unblocks `user`.
    fn unblock(
        &self,
        session: SessionId,
        user: UserId,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>>;

    /// Whether the system lets the app show notifications; `None` where it
    /// has no such switch.
    fn notifications_allowed(&self, cx: &mut App) -> Task<Option<bool>>;

    /// Opens the system's own notification settings.
    fn open_notification_settings(&self, cx: &mut App);

    /// Plays `sound` as it is set up now, whatever its switch says: its id
    /// and how long it sounds. `None` when it would not be heard.
    fn play_sound(&self, sound: AppSound, cx: &mut App) -> Option<(u64, Duration)>;

    /// Cuts the sound `id` of [`Self::play_sound`]; one that ended is left
    /// alone.
    fn stop_sound(&self, id: u64, cx: &mut App);

    /// Reads the current client's saved servers off the UI thread (UI-34);
    /// empty when it is not on this PC or has none.
    fn import_offer(&self, cx: &mut App) -> Task<Vec<ImportServer>>;

    /// Imports what [`Self::import_offer`] last read; `None` when there is
    /// nothing to import.
    fn import_now(&self, cx: &mut App) -> Option<ImportDone>;

    /// Removes the pictures kept on this PC, of every account. `false`
    /// when a file could not be removed.
    fn clear_image_cache(&self, cx: &mut App) -> Task<bool>;

    /// The app version shown in the nav and on About.
    fn version(&self) -> SharedString;
}

/// Registers the settings window as the `Settings` destination.
pub fn register(
    registry: &mut DestinationRegistry,
    models: Entity<ViewModels>,
    settings: Rc<dyn SettingsActions>,
    cx: &mut App,
) {
    actions::bind_keys(cx);
    registry.register(RouteKind::Settings, move |window, cx| {
        let (models, settings) = (models.clone(), Rc::clone(&settings));
        cx.new(|cx| SettingsWindow::new(models, settings, window, cx))
            .into()
    });
}

// The bridge arrives in this crate with pages that follow live values.
use owncord_bridge as _;
