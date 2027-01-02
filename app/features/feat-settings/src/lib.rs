//! `feat-settings` (L5): the settings window (`docs/design/UI-15.md`), drawn
//! over the app while the navigator has it open. Its pages render from the
//! settings registry (`owncord_client::settings::registry`) and change
//! values through the client's `SettingsStore`; a change applies at once.
//!
//! Tabs appear only once their page works (no dead UI).

pub mod about;
pub mod accessibility;
pub mod account;
pub mod actions;
mod activity;
pub mod advanced;
mod appeal_dialog;
pub mod appearance;
pub mod bad_ending;
pub mod camera;
mod controls;
mod devices;
pub mod diagnostics;
pub mod first_start;
mod fold;
mod keep_focus;
pub mod kept_secret;
pub mod keybinds;
mod keyed_rows;
mod mic_test;
pub mod microphone;
pub mod my_uploads;
mod narrow;
pub mod notifications;
mod notify_lists;
pub mod own_themes;
pub mod pages;
pub mod privacy;
mod privacy_page;
pub mod profile;
mod profile_page;
mod questions;
pub mod release_notes;
pub mod search;
mod share;
mod share_test;
pub mod shortcut_list;
pub mod sign_in_notice;
pub mod standing;
pub mod streamer;
pub mod text_images;
mod theme_editor;
mod theme_picture;
mod theme_preview;
mod trusted_servers;
mod trusted_sites;
pub mod update_button;
mod voice_buffer;
pub mod voice_keys;
pub mod whats_new;
pub mod window;
pub mod your_games;
pub mod your_players;

use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyView, App, AppContext as _, Entity, RenderImage, SharedString, Subscription, Task, Window,
};
use owncord_client::account::{AccountApi, AccountError, AccountResult, BoxFuture};
use owncord_client::connection_test::StageResult;
use owncord_client::graphics::{CardProblem, GraphicsCard};
use owncord_client::logs::LogRing;
use owncord_client::my_uploads::UploadsApi;
use owncord_client::sounds::AppSound;
use owncord_client::standing::StandingApi;
use owncord_client::types::{DeviceInfo, SessionId, UserId, UserStatus, VideoViews};
use owncord_client::{DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError, SettingsStore};
use owncord_ui::DestinationRegistry;
use owncord_ui::import_card::{ImportDone, ImportServer};
use owncord_viewmodel::{RouteKind, ViewModels};

pub use first_start::FirstStart;
pub use kept_secret::KeptSecret;
pub use mic_test::{MicMeter, RunningMicTest};
pub use shortcut_list::Shortcuts;
pub use sign_in_notice::SignInNotice;
pub use update_button::UpdateButton;
pub use voice_keys::{KeysNow, VoiceKeysApi};
pub use whats_new::WhatsNew;
pub use window::SettingsWindow;

/// Hears the steps of a connection test, on any thread.
pub type StepHeard = Box<dyn Fn(StageResult) + Send + Sync>;

/// What the settings window asks of the app.
pub trait SettingsActions: 'static {
    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// The audio devices the OS offers now (asked off the UI thread).
    fn audio_devices(&self, cx: &mut App) -> Task<Vec<DeviceInfo>>;

    /// Opens the microphone for its level until the result is dropped, in a
    /// call or not; `None` where there is none to watch.
    fn watch_microphone(&self) -> Option<Box<dyn MicMeter>> {
        None
    }

    /// Lets the user hear themselves until the result is dropped; `None`
    /// where they cannot.
    fn test_microphone(&self) -> Option<Box<dyn RunningMicTest>> {
        None
    }

    /// The user's camera for a look at it: the camera is on while the view
    /// lives and is drawn, and nobody else sees it.
    fn camera_preview(&self, window: &mut Window, cx: &mut App) -> AnyView;

    /// What the camera sees, on a device that scans codes.
    fn scanner(&self) -> Option<VideoViews> {
        None
    }

    /// The graphics cards to choose from (asked off the UI thread), and why
    /// the picked one is not in use. None where there is no choice.
    fn graphics_cards(&self, cx: &mut App) -> (Task<Vec<GraphicsCard>>, Option<CardProblem>) {
        let _ = cx;
        (Task::ready(Vec::new()), None)
    }

    /// Whether this system can share its screens: without that their settings
    /// are not shown.
    fn can_share_screens(&self) -> bool;

    /// Forgets what the user let load from other sites, on every server, so
    /// each asks again.
    fn reset_external_content(&self, cx: &mut App);

    /// Shows the user as `status` on every server; `session` is the one on
    /// screen.
    fn set_status(&self, session: SessionId, status: UserStatus, cx: &mut App);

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

    /// Whether the app starts when the user signs in to the computer, asked
    /// off the UI thread; `None` when the system does not say.
    fn launch_at_login(&self, cx: &mut App) -> Task<Option<bool>>;

    /// Turns that on or off; `false` when the system refused.
    fn set_launch_at_login(&self, on: bool, cx: &mut App) -> Task<bool>;

    /// Reads the current client's saved servers off the UI thread (UI-34);
    /// empty when it is not on this PC or has none.
    fn import_offer(&self, cx: &mut App) -> Task<Vec<ImportServer>>;

    /// Imports the servers [`Self::import_offer`] last read, with all else the
    /// import takes; `None` when there is nothing to import.
    fn import_now(&self, cx: &mut App) -> Task<Option<ImportDone>>;

    /// Removes the pictures kept on this PC, of every account. `false`
    /// when a file could not be removed.
    fn clear_image_cache(&self, cx: &mut App) -> Task<bool>;

    /// Deletes the log files. `false` when one could not be deleted.
    fn clear_logs(&self, cx: &mut App) -> Task<bool>;

    /// Both clears, then most settings go back to their defaults and the app
    /// starts again. `false` when a file could not be removed: then no
    /// setting changes and the app goes on.
    fn clear_all(&self, cx: &mut App) -> Task<bool>;

    /// The account calls of the user signed in on `session`.
    fn account(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn AccountApi>>;

    /// The calls about the files of the user signed in on `session`.
    fn my_uploads(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn UploadsApi>>;

    /// The calls about the user's own standing on `session`'s server;
    /// `None` when they are not signed in there.
    fn standing(&self, session: SessionId, cx: &mut App) -> Option<Arc<dyn StandingApi>>;

    /// The picture file `id` of `session` for a box of `size` physical
    /// pixels, from the server's `preview` of it or the file itself; `None`
    /// while it loads or when it cannot be shown.
    fn picture(
        &self,
        session: SessionId,
        id: &str,
        preview: bool,
        size: (u32, u32),
        cx: &App,
    ) -> Option<Arc<RenderImage>>;

    /// Calls `redraw` when a picture finished loading, while the
    /// subscription lives.
    fn watch_pictures(&self, redraw: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Option<Subscription>;

    /// Runs `work` where the account calls can reach the network.
    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()>;

    /// The newest lines of the app's log.
    fn log(&self) -> Arc<LogRing>;

    /// Shows the log folder in the system's file manager; `false` when
    /// there is none to show.
    fn open_log_folder(&self, cx: &mut App) -> bool;

    /// One connection test of `session`'s server, for [`Self::run`]; it ends
    /// when dropped. `heard` gets each step when it starts and ends.
    fn connection_test(
        &self,
        session: Option<SessionId>,
        microphone: bool,
        heard: StepHeard,
    ) -> BoxFuture<'static, ()>;

    /// The voice engine's state now, as JSON.
    fn voice_state(&self) -> String;

    /// The report for asking for help, as JSON, with the results of the
    /// last connection test.
    fn diagnostics_report(&self, tests: &[StageResult]) -> String;

    /// The voice keys; `None` where the app has none.
    fn voice_keys(&self, cx: &mut App) -> Option<Rc<dyn VoiceKeysApi>>;

    /// The app version shown in the nav and on About.
    fn version(&self) -> SharedString;

    /// The file with the licences of the libraries in the app, which its
    /// packages carry; `None` in a build without it.
    fn third_party_notices(&self) -> Option<PathBuf> {
        None
    }
}

/// Runs an account call through [`SettingsActions::run`] and brings its
/// answer back to the UI thread; the call goes on when the task is dropped
/// only if it is detached.
pub(crate) fn ask<T: Send + 'static>(
    actions: &dyn SettingsActions,
    call: impl Future<Output = AccountResult<T>> + Send + 'static,
    cx: &mut App,
) -> Task<AccountResult<T>> {
    ask_or(actions, AccountError::Failed, call, cx)
}

/// [`ask`] for a call with its own error; `lost` stands in when the app is
/// closing and no answer comes.
pub(crate) fn ask_or<T: Send + 'static, E: Send + 'static>(
    actions: &dyn SettingsActions,
    lost: E,
    call: impl Future<Output = Result<T, E>> + Send + 'static,
    cx: &mut App,
) -> Task<Result<T, E>> {
    let slot = Arc::new(Mutex::new(None));
    let put = Arc::clone(&slot);
    let work = actions.run(
        Box::pin(async move {
            let answer = call.await;
            *put.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
        }),
        cx,
    );
    cx.spawn(async move |_| {
        work.await;
        let answer = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        answer.unwrap_or(Err(lost))
    })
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
