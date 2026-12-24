//! `ConnectBackend` over the client's sign-ins
//! (`owncord_client::flow::SignIns`): each step runs on tokio and resolves on
//! the UI thread. What is pending between steps, what is remembered and what
//! a log out clears are the client's; this adds the screen's part: tasks,
//! notices, toasts, server icons and the import.

mod faces;

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, ImportDone, ImportRowState, ImportServer, LaunchTask,
    NoteToast, RecoverForm, RegisterForm, Registrations, SavedFileNotice, SignInNote,
    SignInRequest, SignedInfo, StepFailure, StepTask,
};
use gpui::{App, Entity, SharedString, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::account::AccountHooks;
use owncord_client::flow::{SecretStore, SignInSteps, SignIns, Step, StepResult};
use owncord_client::import::{Found, ImportIssue, ImportPart, ImportSource, ImportTarget};
use owncord_client::persistence::{LoadIssue, SavedDoc};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::server_icons::ServerIcons;
use owncord_client::types::{FailureKind, PendingCert, SecretString, SessionId, UserId};
use owncord_client::{
    AppPaths, ClientHandle, Persistence, ProfileError, ProfileStore, Registration, SavedServer,
    ServerHealth,
};
use owncord_ui::ServerPictures;
use owncord_viewmodel::ServerList;

/// Runs `step` on the runtime and tells the user what it found about the
/// server `name`.
fn show_notes(
    name: String,
    step: impl Future<Output = Vec<SignInNote>> + Send + 'static,
    cx: &mut App,
) {
    let task = spawn_tokio(cx, step);
    cx.spawn(async move |cx| {
        let Ok(notes) = task.await else {
            return;
        };
        cx.update(|cx| {
            for note in notes {
                note.toast(&name).show(cx);
            }
        });
    })
    .detach();
}

/// The sign-in screen's notice for a saved file that did not load.
fn notice(p: &owncord_client::persistence::LoadProblem) -> SavedFileNotice {
    let path = SharedString::from(p.path.display().to_string());
    match (p.doc, p.issue) {
        (SavedDoc::Folders, _) => SavedFileNotice::FolderUnusable(path),
        (_, LoadIssue::Newer) => SavedFileNotice::Newer(path),
        (SavedDoc::Pins, LoadIssue::Unreadable) => SavedFileNotice::PinsUnreadable(path),
        (SavedDoc::Servers, LoadIssue::Unreadable) => SavedFileNotice::ServersUnreadable(path),
        // Voice stays off this run (D-53); sign-in still works.
        (SavedDoc::IdentityPins, LoadIssue::Unreadable) => {
            SavedFileNotice::VoicePinsUnreadable(path)
        }
        (SavedDoc::Settings, LoadIssue::Unreadable) => SavedFileNotice::SettingsUnreadable(path),
    }
}

/// The production backend.
#[derive(Clone)]
pub struct ClientConnect {
    /// The sign-ins of this run.
    pub(crate) sign_ins: SignIns,
    pub(crate) profiles: Arc<ProfileStore>,
    /// The icons kept on disk.
    pub(crate) icons: Arc<ServerIcons>,
    /// The tabs, whose names follow what the servers say (none in tests).
    pub(crate) servers: Option<WeakEntity<ServerList>>,
    notices: Arc<[SavedFileNotice]>,
    client: ClientHandle,
    /// Where account folders live (warm start, pictures); `None` keeps
    /// none.
    paths: Option<AppPaths>,
    /// Where an import goes; `None` turns the import off (tests).
    import: Option<ImportTarget>,
    /// What the last offer read from the current client.
    found: Arc<Mutex<Option<Found>>>,
    /// The certificate [`ConnectBackend::certificate`] last asked about.
    offered: Arc<Mutex<Option<PendingCert>>>,
}

impl ClientConnect {
    /// A backend over `client` and the saved stores of `persistence`; the
    /// keychain opens on first use.
    pub fn new(client: ClientHandle, persistence: &Persistence) -> Self {
        let notices = persistence.problems().iter().map(notice).collect();
        let import = ImportTarget::new(persistence).with_settings(client.settings());
        let paths = persistence.disk().map(|(p, _)| p.clone());
        let sign_ins = SignIns::new(
            client.clone(),
            Arc::clone(&persistence.pins),
            Arc::clone(&persistence.profiles),
            paths.clone(),
        );
        Self {
            sign_ins,
            profiles: Arc::clone(&persistence.profiles),
            icons: Arc::new(ServerIcons::open(persistence.disk().map(|(p, _)| p))),
            servers: None,
            notices,
            client,
            paths,
            import: Some(import),
            found: Arc::default(),
            offered: Arc::default(),
        }
    }

    /// A backend over `client` driving `steps`, saving servers to
    /// `profiles`.
    pub fn with_steps(
        client: ClientHandle,
        steps: Arc<dyn SignInSteps>,
        profiles: Arc<ProfileStore>,
    ) -> Self {
        Self {
            sign_ins: SignIns::with_steps(client.clone(), steps, Arc::clone(&profiles)),
            profiles,
            icons: Arc::default(),
            servers: None,
            notices: Arc::from([]),
            client,
            paths: None,
            import: None,
            found: Arc::default(),
            offered: Arc::default(),
        }
    }

    /// Names the tabs of `servers` as their servers say.
    #[must_use]
    pub fn naming(mut self, servers: &Entity<ServerList>) -> Self {
        self.servers = Some(servers.downgrade());
        self
    }

    /// Removes the pictures kept on this PC, of every account
    /// (Settings > Advanced). `false` when a file could not be removed.
    pub fn clear_image_cache(&self, cx: &mut App) -> gpui::Task<bool> {
        let (client, paths) = (self.client.clone(), self.paths.clone());
        cx.background_executor()
            .spawn(async move { client.clear_image_cache(paths.as_ref()) })
    }

    /// Logs out of `session` (UI-17); see [`SignIns::log_out`]. Returns
    /// whether the session ends now; `false` when it does already.
    pub fn log_out(&self, session: SessionId, cx: &mut App) -> bool {
        let Some((name, end)) = self.sign_ins.log_out(session) else {
            return false;
        };
        show_notes(name, end, cx);
        true
    }

    /// Ends the sign-ins that are not to outlive this run (at quit).
    pub async fn end_run_sessions(&self) {
        self.sign_ins.end_run_sessions().await;
    }

    /// Removes what earlier log outs could not, once per start.
    pub fn retry_removals(&self, cx: &mut App) {
        if let Some(removals) = self.sign_ins.retry_removals() {
            spawn_tokio(cx, removals).detach();
        }
    }

    /// The hooks for the account signed in on `session`; `None` once it is
    /// not live.
    pub fn account_hooks(&self, session: SessionId) -> Option<Arc<dyn AccountHooks>> {
        self.sign_ins.account_hooks(session)
    }

    /// Closes `session` and leaves everything saved as it is, its sign-in
    /// included: the server stays in the list and can be opened again.
    /// Returns as [`Self::log_out`].
    pub fn close_server(&self, session: SessionId, cx: &mut App) -> bool {
        let Some(close) = self.sign_ins.close(session) else {
            return false;
        };
        spawn_tokio(cx, close).detach();
        true
    }

    /// Removes the server of `session` from the saved list with all it kept
    /// here, and ends the session. Returns as [`Self::log_out`].
    pub fn remove_server(&self, session: SessionId, cx: &mut App) -> bool {
        let Some(key) = self.sign_ins.server_of(session) else {
            return false;
        };
        self.forget_server(&key, cx);
        // A server that is not in the list any more only closes.
        self.close_server(session, cx);
        true
    }

    /// Pins the certificate the user accepted while `session` waited for the
    /// answer, and lets it dial again.
    pub fn trust_for_session(&self, session: SessionId, pending: PendingCert, cx: &mut App) {
        spawn_tokio(cx, self.sign_ins.trust_for_session(session, pending)).detach();
    }

    /// Clears what was kept for `server`, which left the saved list.
    fn clear_server(&self, server: SavedServer, cx: &mut App) {
        ServerPictures::remove(&server.key, cx);
        if let Some(hash) = server.icon.clone() {
            self.drop_icon(&server.key, hash, cx);
        }
        let name = server.shown_name().to_owned();
        show_notes(name, self.sign_ins.forget_server(server), cx);
    }

    fn blocked(&self) -> bool {
        self.notices.iter().any(SavedFileNotice::blocks_sign_in)
    }

    /// Runs a step on the runtime and brings its answer back to the screen.
    fn spawn(&self, cx: &App, step: impl Future<Output = StepResult> + Send + 'static) -> StepTask {
        let task = spawn_tokio(cx, step);
        cx.background_executor().spawn(async move {
            match task.await {
                Ok(answer) => answer.map(backend_step),
                Err(_) => Err(FailureKind::Session.into()),
            }
        })
    }
}

fn backend_step(step: Step) -> BackendStep {
    match step {
        Step::Connected(done, notes) => BackendStep::Connected(SignedInfo {
            session: done.session,
            server: done.server.into(),
            user_name: done.user_name.map(Into::into),
            user: done.user,
            last_channel: done.last_channel,
            notes,
            drafts: done.drafts,
            waiting: done.waiting,
        }),
        Step::NeedsTotp => BackendStep::NeedsTotp,
        Step::Certificate(p) => BackendStep::Certificate(cert_prompt(&p)),
        Step::SigningOut => BackendStep::SigningOut,
        Step::Busy(wait) => BackendStep::Busy(wait),
        Step::Registrations(r) => BackendStep::Registrations(r),
        Step::PendingApproval => BackendStep::PendingApproval,
        Step::OpenAlready(key) => BackendStep::OpenAlready(key.into()),
        Step::Phone(step) => BackendStep::Phone(step),
        Step::NotConnected(kind) => BackendStep::NotConnected(kind),
    }
}

fn cert_prompt(p: &PendingCert) -> CertPrompt {
    CertPrompt {
        host: SharedString::from(p.server_key().as_str().to_owned()),
        fingerprint: SharedString::from(p.fingerprint().to_owned()),
        previous: p.previous().map(|v| SharedString::from(v.to_owned())),
    }
}

/// The answer to a step that the saved files do not allow.
fn refused() -> StepTask {
    gpui::Task::ready(Err(StepFailure::from(FailureKind::Certificate)))
}

impl ConnectBackend for ClientConnect {
    fn sign_in(&self, request: SignInRequest, cx: &mut App) -> StepTask {
        if self.blocked() {
            return refused();
        }
        self.spawn(cx, self.sign_ins.sign_in(request))
    }

    fn secret_store(&self, cx: &mut App) -> gpui::Task<Option<SecretStore>> {
        let task = spawn_tokio(cx, self.sign_ins.secret_store());
        cx.background_executor()
            .spawn(async move { task.await.ok() })
    }

    fn keep_in_files(&self, cx: &mut App) -> gpui::Task<Option<SecretStore>> {
        let task = spawn_tokio(cx, self.sign_ins.keep_in_files());
        cx.background_executor()
            .spawn(async move { task.await.ok() })
    }

    fn come_back(&self, key: &str, user: Option<UserId>, cx: &mut App) -> StepTask {
        if self.blocked() {
            return refused();
        }
        self.spawn(cx, self.sign_ins.come_back(key, user))
    }

    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask {
        self.spawn(cx, self.sign_ins.verify_totp(code))
    }

    fn look_up(&self, address: &str, cx: &mut App) -> StepTask {
        if self.blocked() {
            return refused();
        }
        self.spawn(cx, self.sign_ins.look_up(address))
    }

    fn registrations(&self, address: &str, cx: &mut App) -> gpui::Task<Option<Registrations>> {
        if self.blocked() {
            return gpui::Task::ready(None);
        }
        let task = spawn_tokio(cx, self.sign_ins.registrations(address.to_owned()));
        cx.background_executor()
            .spawn(async move { task.await.ok().flatten() })
    }

    fn register(&self, form: RegisterForm, cx: &mut App) -> StepTask {
        let RegisterForm {
            address,
            username,
            password,
            invite,
            keep,
        } = form;
        if self.blocked() {
            return refused();
        }
        let registration = Registration {
            username,
            password,
            invite,
        };
        self.spawn(cx, self.sign_ins.register(address, registration, keep))
    }

    fn recover(&self, form: RecoverForm, cx: &mut App) -> StepTask {
        let RecoverForm {
            address,
            username,
            secret,
            new_password,
            keep,
        } = form;
        if self.blocked() {
            return refused();
        }
        let step = (self.sign_ins).recover(address, username, secret, new_password, keep);
        self.spawn(cx, step)
    }

    fn trust_certificate(&self, fingerprint: SharedString, cx: &mut App) -> StepTask {
        self.spawn(cx, self.sign_ins.trust_certificate(fingerprint.to_string()))
    }

    fn certificate(&self, address: &str, cx: &mut App) -> gpui::Task<Option<CertPrompt>> {
        if self.blocked() {
            return gpui::Task::ready(None);
        }
        let task = spawn_tokio(cx, self.sign_ins.certificate_of(address.to_owned()));
        let offered = Arc::clone(&self.offered);
        cx.spawn(async move |_| {
            let pending = task.await.ok().flatten()?;
            let prompt = cert_prompt(&pending);
            *offered.lock().unwrap_or_else(PoisonError::into_inner) = Some(pending);
            Some(prompt)
        })
    }

    fn vouch(&self, invite: &InviteInput) {
        self.sign_ins.vouch(invite);
    }

    fn trust_offered(&self, shown: &CertPrompt, cx: &mut App) -> StepTask {
        // Only the certificate the user saw is pinned.
        let mut offered = self.offered.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = offered.take();
        drop(offered);
        let Some(pending) = pending.filter(|p| cert_prompt(p) == *shown) else {
            return gpui::Task::ready(Err(FailureKind::Certificate.into()));
        };
        let task = spawn_tokio(cx, self.sign_ins.trust(pending));
        cx.background_executor().spawn(async move {
            match task.await {
                Ok(done) => done.map(|()| BackendStep::Trusted),
                Err(_) => Err(FailureKind::Certificate.into()),
            }
        })
    }

    fn phone_code(&self, address: &str, cx: &mut App) -> StepTask {
        if self.blocked() {
            return refused();
        }
        self.spawn(cx, self.sign_ins.phone_code(address.to_owned()))
    }

    fn wait_for_phone(&self, cx: &mut App) -> StepTask {
        self.spawn(cx, self.sign_ins.wait_for_phone())
    }

    fn retry_connect(&self, cx: &mut App) -> StepTask {
        self.spawn(cx, self.sign_ins.retry_connect())
    }

    fn abandon(&self, cx: &mut App) {
        (self.letting_go())(cx);
    }

    fn cancel(&self, cx: &mut App) -> bool {
        let end = self.sign_ins.cancel();
        let cancelled = end.is_some();
        if let Some(end) = end {
            spawn_tokio(cx, end).detach();
        }
        cancelled
    }

    fn letting_go(&self) -> Box<dyn FnOnce(&mut App)> {
        let let_go = self.sign_ins.let_go();
        Box::new(move |cx| {
            if let Some(end) = let_go() {
                spawn_tokio(cx, end).detach();
            }
        })
    }

    fn saved_servers(&self) -> Vec<SavedServer> {
        self.profiles.list()
    }

    fn forget_server(&self, key: &str, cx: &mut App) {
        if let Some(server) = self.profiles.forget(key) {
            self.clear_server(server, cx);
        }
    }

    fn saved_file_notices(&self) -> Vec<SavedFileNotice> {
        self.notices.to_vec()
    }

    fn account_deleted(&self) -> bool {
        self.sign_ins.account_deleted()
    }

    fn add_server(&self, name: &str, address: &str) -> Result<String, ProfileError> {
        self.profiles.add(name, address)
    }

    fn edit_server(
        &self,
        key: &str,
        name: &str,
        address: &str,
        cx: &mut App,
    ) -> Result<String, ProfileError> {
        let (now, left) = self.profiles.edit(key, name, address)?;
        if let Some(server) = left {
            self.clear_server(server, cx);
        } else {
            self.name_tab(&now, cx);
        }
        Ok(now)
    }

    fn set_auto_login(&self, key: &str, on: bool) -> bool {
        self.profiles.set_auto_login(key, on).unwrap_or(false)
    }

    fn launch_servers(&self) -> Vec<String> {
        if self.blocked() {
            return Vec::new();
        }
        (self.profiles.auto_logins().into_iter())
            .map(|s| s.key)
            .collect()
    }

    fn launch(&self, key: &str, cx: &mut App) -> LaunchTask {
        let task = spawn_tokio(cx, self.sign_ins.launch(key));
        cx.background_executor().spawn(async move {
            match task.await {
                Ok(answer) => answer.map(|a| a.map(backend_step)),
                Err(_) => Some(Err(FailureKind::Session.into())),
            }
        })
    }

    fn import_offer(&self, cx: &mut App) -> gpui::Task<Vec<ImportServer>> {
        if self.import.is_none() {
            return gpui::Task::ready(Vec::new());
        }
        let slot = Arc::clone(&self.found);
        cx.background_executor().spawn(async move {
            let found = ImportSource::discover()
                .map(|s| s.read())
                .unwrap_or_default();
            let offer = found.servers.iter().map(import_server).collect();
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
            offer
        })
    }

    fn import_answered(&self) -> bool {
        self.import.as_ref().is_none_or(ImportTarget::answered)
    }

    fn import_now(&self, cx: &mut App) -> Option<ImportDone> {
        let target = self.import.as_ref()?;
        let found = self
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        let before: Vec<String> = self.profiles.list().into_iter().map(|s| s.key).collect();
        let report = target.apply(&found);
        crate::follow::notifications::levels_changed(cx);
        self.client.peer_volumes_imported();
        let mut done = import_rows(&found.servers, &before, &report.servers.added_keys);
        done.pins_missed = pins_missed(&report.issues);
        done.settings = report.settings;
        Some(done)
    }

    fn decline_import(&self) {
        if let Some(target) = &self.import {
            target.decline();
        }
    }

    fn check_health(&self, address: &str, cx: &mut App) -> gpui::Task<ServerHealth> {
        let (this, address) = (self.clone(), address.to_owned());
        let asked = address.clone();
        let task = spawn_tokio(cx, async move {
            this.sign_ins.flow().await.health(&address).await
        });
        let (this, address) = (self.clone(), asked);
        cx.spawn(async move |cx| {
            let (health, info) = task.await.unwrap_or((ServerHealth::Unreachable, None));
            if let Some(info) = info {
                this.learn(&address, &info, cx);
            }
            health
        })
    }
}

fn import_server(s: &SavedServer) -> ImportServer {
    ImportServer {
        key: SharedString::from(s.key.clone()),
        name: SharedString::from(s.name.clone()),
        address: SharedString::from(s.address.clone()),
    }
}

/// Whether any certificate or voice pins were not read or not kept.
fn pins_missed(issues: &[(ImportPart, ImportIssue)]) -> bool {
    issues
        .iter()
        .any(|(part, _)| matches!(part, ImportPart::CertPins | ImportPart::PeerPins))
}

/// Each offered server and what the import did with it: added, already
/// saved before, or neither (the list was full or not saved this run).
fn import_rows(offered: &[SavedServer], before: &[String], added: &[String]) -> ImportDone {
    let rows = offered
        .iter()
        .map(|s| {
            let state = if added.contains(&s.key) {
                ImportRowState::Imported
            } else if before.contains(&s.key) {
                ImportRowState::AlreadyHere
            } else {
                ImportRowState::Skipped
            };
            (import_server(s), state)
        })
        .collect();
    ImportDone {
        rows,
        pins_missed: false,
        settings: 0,
    }
}

#[cfg(test)]
mod tests;
