//! `ConnectBackend` over the client's sign-ins
//! (`owncord_client::flow::SignIns`): each step runs on tokio and resolves on
//! the UI thread. What is pending between steps, what is remembered and what
//! a log out clears are the client's; this adds the screen's part: tasks,
//! notices, toasts, server icons and the import.

mod discover;
mod faces;
mod import;
mod imported;
mod steps;

mod notice;

use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use feat_connect::{
    BackendStep, CertPrompt, ConnectBackend, Discovery, ImportDone, ImportServer, LaunchTask,
    RecoverForm, RegisterForm, Registrations, SavedFileNotice, SignInRequest, StepFailure,
    StepTask,
};
use gpui::{App, Entity, SharedString, WeakEntity};
use owncord_bridge::{ask, spawn_tokio};
use owncord_client::account::AccountHooks;
use owncord_client::flow::{SecretStore, SignInSteps, SignIns, StepResult};
use owncord_client::import::ImportTarget;
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::server_icons::ServerIcons;
use owncord_client::server_list::PublicServers;
use owncord_client::types::{FailureKind, PendingCert, SecretString, SessionId, UserId};
use owncord_client::{
    AppPaths, ClientHandle, Persistence, ProfileError, ProfileStore, Registration, SavedServer,
    ServerHealth,
};
use owncord_ui::ServerPictures;
use owncord_viewmodel::ServerList;

use crate::actions::connect::import::Import;
use crate::actions::connect::steps::{backend_step, cert_prompt};

use notice::{notice, show_notes};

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
    import: Import,
    /// The certificate [`ConnectBackend::certificate`] last asked about.
    offered: Arc<Mutex<Option<PendingCert>>>,
    /// The public server list, as this run has it.
    public: Arc<PublicServers>,
}

impl ClientConnect {
    /// A backend over `client` and the saved stores of `persistence`; the
    /// keychain opens on first use. `steps` sign in instead (measurements).
    pub fn new(
        client: ClientHandle,
        persistence: &Persistence,
        steps: Option<Arc<dyn SignInSteps>>,
    ) -> Self {
        let notices = persistence.problems().iter().filter_map(notice).collect();
        let import = ImportTarget::new(persistence).with_settings(client.settings());
        let paths = persistence.disk().map(|(p, _)| p.clone());
        let (pins, profiles) = (&persistence.pins, Arc::clone(&persistence.profiles));
        let sign_ins = match steps {
            Some(steps) => SignIns::with_steps(client.clone(), steps, profiles),
            None => SignIns::new(client.clone(), Arc::clone(pins), profiles, paths.clone()),
        };
        Self {
            sign_ins,
            profiles: Arc::clone(&persistence.profiles),
            icons: Arc::new(ServerIcons::open(persistence.disk().map(|(p, _)| p))),
            servers: None,
            notices,
            client,
            paths,
            import: Import::to(import),
            offered: Arc::default(),
            public: Arc::default(),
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
            import: Import::default(),
            offered: Arc::default(),
            public: Arc::default(),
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
        let Some((server, end)) = self.sign_ins.log_out(session) else {
            return false;
        };
        show_notes(server, end, cx);
        true
    }

    /// Ends the sign-ins that are not to outlive this run (at quit).
    pub async fn end_run_sessions(&self) {
        self.sign_ins.end_run_sessions().await;
    }

    /// Removes what earlier log outs, removed servers and replaced accounts
    /// left, at the start.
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
        self.import.forget_drafts(&server.key);
        crate::alerts::server_removed(&server.key, cx);
        crate::follow::server_choices::removed(&server.key, &self.client, cx);
        if let Some(hash) = server.icon.clone() {
            self.drop_icon(&server.key, hash, cx);
        }
        let name = (server.key.clone(), server.shown_name().to_owned());
        show_notes(name, self.sign_ins.forget_server(server), cx);
    }

    fn blocked(&self) -> bool {
        self.notices.iter().any(SavedFileNotice::blocks_sign_in)
    }

    /// Runs a step on the runtime and brings its answer back to the screen.
    fn spawn(&self, cx: &App, step: impl Future<Output = StepResult> + Send + 'static) -> StepTask {
        let (import, client) = (self.import.clone(), self.client.clone());
        ask(cx, FailureKind::Session.into(), async move {
            let step = step.await?;
            Ok(backend_step(import.join_drafts(&client, step)))
        })
    }

    /// [`Self::spawn`] for a step of the launch.
    fn spawn_launch(
        &self,
        cx: &App,
        step: impl Future<Output = Option<StepResult>> + Send + 'static,
    ) -> LaunchTask {
        let task = spawn_tokio(cx, step);
        let (import, client) = (self.import.clone(), self.client.clone());
        cx.background_executor().spawn(async move {
            match task.await {
                Ok(answer) => {
                    answer.map(|a| a.map(|step| backend_step(import.join_drafts(&client, step))))
                }
                Err(_) => Some(Err(FailureKind::Session.into())),
            }
        })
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
        let trust = self.sign_ins.trust(pending);
        ask(cx, FailureKind::Certificate.into(), async move {
            trust.await.map(|()| BackendStep::Trusted)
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

    fn close_ended(&self, session: SessionId, cx: &mut App) {
        self.close_server(session, cx);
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

    fn set_auto_login(&self, key: &str, on: bool, cx: &mut App) -> gpui::Task<bool> {
        let task = spawn_tokio(cx, self.sign_ins.set_auto_login(key, on));
        cx.background_executor()
            .spawn(async move { task.await.unwrap_or(false) })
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
        self.spawn_launch(cx, self.sign_ins.launch(key))
    }

    fn renew(&self, session: SessionId, cx: &mut App) -> LaunchTask {
        self.spawn_launch(cx, self.sign_ins.renew(session))
    }

    fn import_offer(&self, cx: &mut App) -> gpui::Task<Vec<ImportServer>> {
        self.import.offer(cx)
    }

    fn import_answered(&self) -> bool {
        self.import.answered()
    }

    fn import_now(&self, cx: &mut App) -> gpui::Task<Option<ImportDone>> {
        (self.import).run(Arc::clone(&self.profiles), self.client.clone(), cx)
    }

    fn decline_import(&self) {
        self.import.decline();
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

    fn discovery(&self) -> Option<Rc<dyn Discovery>> {
        discover::list(&self.client, &self.public)
    }
}

#[cfg(test)]
mod tests;
