//! `SettingsActions` over `ClientHandle`.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_connect::ConnectBackend as _;
use feat_settings::{MicMeter, RunningMicTest, SettingsActions, StepHeard, VoiceKeysApi};
use feat_voice_ui::CameraCheck;
use gpui::{
    AnyView, App, AppContext as _, Empty, RenderImage, SharedString, Subscription, Task,
    WeakEntity, Window,
};
use owncord_bridge::{ask, run};
use owncord_client::account::{AccountApi, BoxFuture};
use owncord_client::connection_test::{MicrophoneProbe, StageResult, StageStatus};
use owncord_client::diagnostics::{self, AppFacts};
use owncord_client::event_log::Event;
use owncord_client::graphics::{CardProblem, GraphicsCard};
use owncord_client::images::{ImageSource, ImageState};
use owncord_client::logs::LogRing;
use owncord_client::my_uploads::UploadsApi;
use owncord_client::platform::{System, can_open_folders, memory_mib};
use owncord_client::sounds::AppSound;
use owncord_client::standing::StandingApi;
use owncord_client::support::{ReportParts, changed_settings};
use owncord_client::types::{
    DeviceInfo, PresenceChange, SessionId, UserId, UserStatus, VideoViews,
};
use owncord_client::{
    ClientError, ClientHandle, DmPrivacy, PrivacyError, ProfileChanges, ProfileEditError,
    ProfileStore, SettingsStore, platform,
};
use owncord_services::Pictures;
use owncord_ui::import_card::{ImportDone, ImportServer};

use owncord_viewmodel::ViewModels;

use crate::actions::call::SCANS_CODES;
use crate::actions::connect::ClientConnect;
use crate::actions::device_names::told_apart;
use crate::process::logging::Logs;

/// The production settings actions: values go to the client's store; Log
/// out goes through the sign-in backend, which owns the saved sign-ins.
/// The view models are for redrawing the messages, the log is what
/// Diagnostics & logs shows.
pub struct ClientSettings {
    /// Where the actions go.
    pub client: ClientHandle,
    /// Signs in and out.
    pub connect: ClientConnect,
    /// What the screens show.
    pub models: WeakEntity<ViewModels>,
    /// What Diagnostics & logs shows.
    pub logs: Logs,
}

impl SettingsActions for ClientSettings {
    fn store(&self) -> Arc<SettingsStore> {
        self.client.settings()
    }

    fn audio_devices(&self, cx: &mut App) -> Task<Vec<DeviceInfo>> {
        let client = self.client.clone();
        cx.background_executor()
            .spawn(async move { told_apart(client.audio_devices()) })
    }

    fn watch_microphone(&self) -> Option<Box<dyn MicMeter>> {
        Some(Box::new(self.client.watch_microphone()))
    }

    fn test_microphone(&self) -> Option<Box<dyn RunningMicTest>> {
        Some(Box::new(self.client.test_microphone()))
    }

    fn camera_preview(&self, window: &mut Window, cx: &mut App) -> AnyView {
        match self.models.upgrade() {
            Some(models) => {
                let videos = self.client.video();
                cx.new(|cx| CameraCheck::new(&models, &videos, window, cx))
                    .into()
            }
            // The app is closing.
            None => cx.new(|_| Empty).into(),
        }
    }

    fn scanner(&self) -> Option<VideoViews> {
        SCANS_CODES.then(|| self.client.video())
    }

    fn graphics_cards(&self, cx: &mut App) -> (Task<Vec<GraphicsCard>>, Option<CardProblem>) {
        crate::window::graphics::choices(cx)
    }

    fn can_share_screens(&self) -> bool {
        crate::actions::call::CAN_SHARE_SCREENS
    }

    fn reset_external_content(&self, cx: &mut App) {
        crate::follow::text_images::reset_external_content(&self.models, cx);
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        if self.connect.log_out(session, cx) {
            crate::actions::chat::leave(&self.models, session, cx);
        }
    }

    fn set_status(&self, session: SessionId, status: UserStatus, _: &mut App) {
        set_status(&self.client, session, status);
    }

    fn update_profile(
        &self,
        session: SessionId,
        changes: ProfileChanges,
        cx: &mut App,
    ) -> Task<Result<(), ProfileEditError>> {
        let client = self.client.clone();
        let lost = ProfileEditError::Client(ClientError::NoSession);
        ask(cx, lost, async move {
            client.update_profile(session, changes).await
        })
    }

    fn dm_privacy(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        let client = self.client.clone();
        privacy_task(cx, async move { client.dm_privacy(session).await })
    }

    fn set_dm_privacy(
        &self,
        session: SessionId,
        value: DmPrivacy,
        cx: &mut App,
    ) -> Task<Result<DmPrivacy, PrivacyError>> {
        let client = self.client.clone();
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
        let client = self.client.clone();
        privacy_task(cx, async move { client.blocked_users(session).await })
    }

    fn unblock(
        &self,
        session: SessionId,
        user: UserId,
        cx: &mut App,
    ) -> Task<Result<(), PrivacyError>> {
        let client = self.client.clone();
        privacy_task(cx, async move { client.unblock(session, user).await })
    }

    fn notifications_allowed(&self, cx: &mut App) -> Task<Option<bool>> {
        cx.background_executor()
            .spawn(async { platform::notifications_allowed() })
    }

    fn open_notification_settings(&self, cx: &mut App) {
        // An iPhone that was not asked yet asks; its settings page has no
        // switch for the app before that.
        let asked = cx
            .background_executor()
            .spawn(async { platform::ask_for_notifications() });
        cx.spawn(async move |cx| {
            if !asked.await {
                cx.update(|cx| cx.open_url(platform::NOTIFICATION_SETTINGS_URL));
            }
        })
        .detach();
    }

    fn launch_at_login(&self, cx: &mut App) -> Task<Option<bool>> {
        cx.background_executor()
            .spawn(async { platform::launch_at_login() })
    }

    fn set_launch_at_login(&self, on: bool, cx: &mut App) -> Task<bool> {
        cx.background_executor()
            .spawn(async move { platform::set_launch_at_login(on) })
    }

    fn play_sound(&self, sound: AppSound, cx: &mut App) -> Option<(u64, Duration)> {
        crate::alerts::sounds::play(sound, cx)
    }

    fn stop_sound(&self, id: u64, cx: &mut App) {
        crate::alerts::sounds::stop(id, cx);
    }

    fn import_offer(&self, cx: &mut App) -> Task<Vec<ImportServer>> {
        self.connect.import_offer(cx)
    }

    fn import_now(&self, cx: &mut App) -> Task<Option<ImportDone>> {
        self.connect.import_now(cx)
    }

    fn clear_image_cache(&self, cx: &mut App) -> Task<bool> {
        self.connect.clear_image_cache(cx)
    }

    fn clear_logs(&self, cx: &mut App) -> Task<bool> {
        let (logs, events) = (self.logs.clone(), self.client.event_log());
        cx.background_executor().spawn(async move {
            let events = events.clear(crate::process::logging::FLUSH);
            logs.clear() && events
        })
    }

    fn clear_all(&self, cx: &mut App) -> Task<bool> {
        let clear = |cx: &mut App| {
            let (images, logs) = (self.clear_image_cache(cx), self.clear_logs(cx));
            cx.background_executor()
                .spawn(async move { images.await & logs.await })
        };
        crate::process::restart::clear_and_restart(self.store(), clear, cx)
    }

    fn account(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn AccountApi>> {
        let hooks = self.connect.account_hooks(session)?;
        Some(Arc::new(self.client.account(session, hooks)?))
    }

    fn my_uploads(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn UploadsApi>> {
        Some(Arc::new(self.client.my_uploads(session)?))
    }

    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        Some(Arc::new(self.client.moderation(session)?))
    }

    fn picture(
        &self,
        session: SessionId,
        id: &str,
        preview: bool,
        size: (u32, u32),
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        match Pictures::get(session, ImageSource::attachment(id, preview), size, cx) {
            ImageState::Ready(picture) => Some(picture),
            ImageState::Loading | ImageState::Failed(_) => None,
        }
    }

    fn watch_pictures(&self, redraw: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Option<Subscription> {
        Some(cx.observe(&Pictures::tick(cx)?, move |_, cx| redraw(cx)))
    }

    fn run(&self, work: BoxFuture<'static, ()>, cx: &mut App) -> Task<()> {
        run(cx, work)
    }

    fn log(&self) -> Arc<LogRing> {
        Arc::clone(&self.logs.kept)
    }

    fn open_log_folder(&self, cx: &mut App) -> bool {
        let Some(dir) = self.logs.dir.as_deref().filter(|_| can_open_folders()) else {
            return false;
        };
        cx.open_with_system(dir);
        true
    }

    fn connection_test(
        &self,
        session: Option<SessionId>,
        microphone: bool,
        heard: StepHeard,
    ) -> BoxFuture<'static, ()> {
        let microphone =
            microphone.then(|| Arc::new(crate::voice::Microphone) as Arc<dyn MicrophoneProbe>);
        let test = self.client.connection_test(session, microphone);
        let events = self.client.event_log();
        Box::pin(test.run(move |r: StageResult| {
            if r.status != StageStatus::Running {
                events.record(Event::Test {
                    stage: r.stage,
                    status: r.status,
                    detail: r.detail,
                });
            }
            heard(r);
        }))
    }

    fn voice_state(&self) -> String {
        diagnostics::voice_state(&self.client)
    }

    fn diagnostics_report(&self, tests: &[StageResult]) -> String {
        about(&self.client, &self.connect.profiles, tests)
    }

    fn voice_keys(&self, cx: &mut App) -> Option<Rc<dyn VoiceKeysApi>> {
        crate::voice::shortcuts::page::AppVoiceKeys::of(cx)
    }

    fn version(&self) -> SharedString {
        SharedString::new_static(env!("CARGO_PKG_VERSION"))
    }

    fn third_party_notices(&self) -> Option<PathBuf> {
        owncord_client::updater::third_party_notices()
    }
}

/// Shows the user as `status` on the server of `session`.
pub(crate) fn set_status(client: &ClientHandle, session: SessionId, status: UserStatus) {
    let change = PresenceChange {
        status: Some(status),
        ..PresenceChange::default()
    };
    if let Err(e) = client.set_presence(session, change) {
        tracing::warn!(error = %e, "status change not queued");
    }
}

/// Runs a privacy call on the client's runtime; a runtime that is gone
/// answers as a lost session.
pub(crate) fn privacy_task<T: Send + 'static>(
    cx: &App,
    call: impl std::future::Future<Output = Result<T, PrivacyError>> + Send + 'static,
) -> Task<Result<T, PrivacyError>> {
    ask(cx, PrivacyError::Client(ClientError::NoSession), call)
}

/// What the app knows about itself now.
fn about(client: &ClientHandle, saved: &ProfileStore, tests: &[StageResult]) -> String {
    let app = AppFacts {
        version: env!("CARGO_PKG_VERSION"),
        running_s: crate::process::metrics::since_start().as_secs(),
        memory_mib: memory_mib(),
        system: System::read(),
        drawing: crate::window::drawing::drawing(),
    };
    diagnostics::report(client, &app, saved, tests)
}

/// The parts of a report for asking for help; `logs` is the log folder.
pub fn report_parts(
    client: &ClientHandle,
    saved: &ProfileStore,
    logs: Option<PathBuf>,
    tests: &[StageResult],
) -> ReportParts {
    ReportParts {
        version: env!("CARGO_PKG_VERSION"),
        about: about(client, saved, tests),
        settings: changed_settings(&client.settings()),
        last_run: None,
        logs,
    }
}
