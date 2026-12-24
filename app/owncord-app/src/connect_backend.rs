//! `ConnectBackend` over the client's sign-ins
//! (`owncord_client::flow::SignIns`): each step runs on tokio and resolves on
//! the UI thread. What is pending between steps, what is remembered and what
//! a log out clears are the client's; this adds the screen's part: tasks,
//! notices, toasts, server icons and the import.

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
/// server `key`, shown as `name`.
fn show_notes(
    key: String,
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
            let name = owncord_ui::streamer::server_text(&key, &name, cx);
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
        (SavedDoc::Games, LoadIssue::Unreadable) => SavedFileNotice::GamesUnreadable(path),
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
        let key = self.sign_ins.server_of(session).unwrap_or_default();
        let Some((name, end)) = self.sign_ins.log_out(session) else {
            return false;
        };
        show_notes(key, name, end, cx);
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
        crate::alerts::server_removed(&server.key, cx);
        crate::server_choices::removed(&server.key, &self.client, cx);
        if let Some(hash) = server.icon.clone() {
            self.drop_icon(&server.key, hash, cx);
        }
        let (key, name) = (server.key.clone(), server.shown_name().to_owned());
        show_notes(key, name, self.sign_ins.forget_server(server), cx);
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
        crate::notifications::levels_changed(cx);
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
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::mpsc::sync_channel;
    use std::time::{Duration, Instant};

    use gpui::{AppContext as _, TestAppContext};
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::test_support::FakeSignIn;
    use owncord_client::types::{ServerRetention, SessionId, Unreached};
    use owncord_client::{Client, ClientTimings};
    use owncord_testserver::pending_cert;
    use owncord_voice::UnavailableEngine;

    use owncord_client::flow::{KeepChoice, Removed, StepFuture};
    use owncord_client::types::ServerInfo;
    use owncord_client::{
        ClientError, ClientHandle, Connected, FlowError, Parts, RegisterStep, Retry, SavedPassword,
        ServerHealth, SignInFlow, SignInStep, SignedIn, Target, TotpChallenge,
    };

    use super::*;

    type StepResult = Result<BackendStep, StepFailure>;

    /// Every saved file that did not load is named on the sign-in screen:
    /// unreadable voice peer pins with a notice that leaves sign-in on.
    #[test]
    fn every_unreadable_saved_file_has_a_notice() {
        use owncord_client::persistence::LoadProblem;
        let at = |doc, issue| {
            notice(&LoadProblem {
                doc,
                issue,
                path: std::path::PathBuf::from("/data/f.json"),
            })
        };
        let path = SharedString::from("/data/f.json");
        let voice = at(SavedDoc::IdentityPins, LoadIssue::Unreadable);
        assert_eq!(voice, SavedFileNotice::VoicePinsUnreadable(path.clone()));
        assert!(!voice.blocks_sign_in());
        assert_eq!(
            at(SavedDoc::Pins, LoadIssue::Unreadable),
            SavedFileNotice::PinsUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::Servers, LoadIssue::Unreadable),
            SavedFileNotice::ServersUnreadable(path.clone())
        );
        assert_eq!(
            at(SavedDoc::IdentityPins, LoadIssue::Newer),
            SavedFileNotice::Newer(path)
        );
    }

    type Release = tokio::sync::oneshot::Receiver<()>;

    enum Password {
        Totp,
        SignedIn,
        Cert(&'static str),
        Fail,
        Refused,
        Busy,
    }

    #[derive(Clone)]
    enum Connect {
        Ok,
        /// Connected as the client's next session: ids are never reused.
        Next,
        SignOutPending,
        Fail,
    }

    /// The answer about a kept session; none is kept once these run out.
    enum Session {
        Live,
        Cert(&'static str),
        Unreachable,
        Busy,
    }

    /// The answer to a call that is not a sign-in.
    enum Account {
        Ok,
        SignedIn,
        Cert(&'static str),
        Refused,
    }

    /// Steps answered from queues; the code step is the real challenge
    /// over an endpoint that accepts any code.
    struct FakeSteps {
        flow: SignInFlow,
        sessions: Mutex<VecDeque<Session>>,
        /// A session token was kept, which nobody asked the server about.
        has_token: Mutex<bool>,
        password: Mutex<VecDeque<Password>>,
        connect: Mutex<VecDeque<Connect>>,
        trusted: Mutex<Vec<String>>,
        forgotten: Mutex<Vec<(String, Vec<i64>)>>,
        /// Passwords the password step was given.
        typed: Mutex<Vec<String>>,
        /// The fake keychain's remembered passwords.
        kept: Mutex<std::collections::HashMap<(String, i64), String>>,
        /// The fake keychain does not answer.
        locked: Mutex<bool>,
        /// What `server_info`, `register` and `recover` meet, and which was
        /// called.
        account: Mutex<VecDeque<Account>>,
        asked: Mutex<Vec<&'static str>>,
        /// What each `connect` was told about remembering the account.
        remembered: Mutex<Vec<bool>>,
        /// Sign-ins a later start was asked to remove.
        removed: Mutex<Vec<(String, i64)>>,
        /// Tokens moved out of the keychain, to last this run only.
        run_only: Mutex<Vec<(String, i64)>>,
        /// Sessions of sign-ins that never connected, ended.
        ended: Mutex<u32>,
        /// Steps that answer only once their sender is used.
        held: Mutex<std::collections::HashMap<&'static str, Release>>,
        /// What a server says about itself with its health, and its icon.
        info: Mutex<Option<ServerInfo>>,
        icon: Mutex<Vec<u8>>,
    }

    impl FakeSteps {
        fn new(password: Vec<Password>, connect: Vec<Connect>) -> Arc<Self> {
            Arc::new(Self {
                flow: SignInFlow::in_memory(),
                sessions: Mutex::default(),
                has_token: Mutex::default(),
                password: Mutex::new(password.into()),
                connect: Mutex::new(connect.into()),
                trusted: Mutex::default(),
                forgotten: Mutex::default(),
                typed: Mutex::default(),
                kept: Mutex::default(),
                locked: Mutex::default(),
                account: Mutex::default(),
                asked: Mutex::default(),
                info: Mutex::default(),
                icon: Mutex::default(),
                remembered: Mutex::default(),
                removed: Mutex::default(),
                run_only: Mutex::default(),
                ended: Mutex::default(),
                held: Mutex::default(),
            })
        }

        /// Holds the next `step` ("session", "password", "ready", "connect") until the sender
        /// goes.
        fn hold(&self, step: &'static str) -> tokio::sync::oneshot::Sender<()> {
            let (release, held) = tokio::sync::oneshot::channel();
            self.held.lock().unwrap().insert(step, held);
            release
        }

        async fn held(&self, step: &'static str) {
            let held = self.held.lock().unwrap().remove(step);
            if let Some(held) = held {
                held.await.ok();
            }
        }
    }

    impl FakeSteps {
        fn account(&self, call: &'static str) -> Result<(), FlowError> {
            self.asked.lock().unwrap().push(call);
            let next = self.account.lock().unwrap().pop_front();
            match next {
                Some(Account::Ok | Account::SignedIn) => Ok(()),
                Some(Account::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                    "chat.example:443",
                    fp,
                    None,
                ))),
                Some(Account::Refused) | None => {
                    Err(owncord_client::test_support::refused_password())
                }
            }
        }

        async fn signed() -> SignedIn {
            match FakeSignIn::password_step(false).await.unwrap() {
                SignInStep::SignedIn(signed) => signed,
                SignInStep::NeedsTotp(_) => panic!("no code was asked for"),
            }
        }
    }

    impl SignInSteps for FakeSteps {
        fn register<'a>(
            &'a self,
            _target: &'a Target,
            _registration: Registration,
        ) -> StepFuture<'a, Result<RegisterStep, FlowError>> {
            let front = self.account.lock().unwrap();
            let signed_in = matches!(front.front(), Some(Account::SignedIn));
            drop(front);
            let answer = self.account("register");
            Box::pin(async move {
                answer?;
                Ok(if signed_in {
                    RegisterStep::SignedIn(Self::signed().await)
                } else {
                    RegisterStep::PendingApproval
                })
            })
        }

        fn recover<'a>(
            &'a self,
            _target: &'a Target,
            _username: String,
            _secret: SecretString,
            _new_password: SecretString,
        ) -> StepFuture<'a, Result<SignedIn, FlowError>> {
            let answer = self.account("recover");
            Box::pin(async move {
                answer?;
                Ok(Self::signed().await)
            })
        }

        fn server_info<'a>(
            &'a self,
            _target: &'a Target,
        ) -> StepFuture<'a, Result<ServerInfo, FlowError>> {
            let answer = self.account("server_info");
            Box::pin(async move { answer.map(|()| ServerInfo::default()) })
        }

        fn target(&self, address: &str) -> Result<Target, FlowError> {
            self.flow.target(address)
        }

        fn password<'a>(
            &'a self,
            _target: &'a Target,
            _username: String,
            password: SecretString,
        ) -> StepFuture<'a, Result<SignInStep, FlowError>> {
            use owncord_client::types::ExposeSecret as _;
            self.typed
                .lock()
                .unwrap()
                .push(password.expose_secret().to_owned());
            let next = self.password.lock().unwrap().pop_front();
            Box::pin(async move {
                self.held("password").await;
                match next {
                    Some(Password::Totp) => Ok(FakeSignIn::password_step(true).await.unwrap()),
                    Some(Password::SignedIn) => Ok(FakeSignIn::password_step(false).await.unwrap()),
                    Some(Password::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                        "chat.example:443",
                        fp,
                        None,
                    ))),
                    Some(Password::Refused) => {
                        Err(owncord_client::test_support::refused_password())
                    }
                    Some(Password::Busy) => Err(owncord_client::test_support::busy_server(20)),
                    Some(Password::Fail) | None => Err(FlowError::Client(ClientError::Busy)),
                }
            })
        }

        fn kept_session<'a>(
            &'a self,
            _target: &'a Target,
            _user: UserId,
            _remembered: bool,
        ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>> {
            let next = self.sessions.lock().unwrap().pop_front();
            Box::pin(async move {
                self.held("session").await;
                match next {
                    None => Ok(None),
                    Some(Session::Live) => Ok(Some(SignedIn {
                        kept: true,
                        ..Self::signed().await
                    })),
                    Some(Session::Cert(fp)) => Err(FlowError::Certificate(pending_cert(
                        "chat.example:443",
                        fp,
                        None,
                    ))),
                    Some(Session::Unreachable) => {
                        Err(owncord_client::test_support::unreachable_server())
                    }
                    Some(Session::Busy) => Err(owncord_client::test_support::busy_server(20)),
                }
            })
        }

        fn unasked_session<'a>(
            &'a self,
            _target: &'a Target,
            _user: UserId,
            _username: String,
        ) -> StepFuture<'a, Option<SignedIn>> {
            let has_token = *self.has_token.lock().unwrap();
            Box::pin(async move {
                if !has_token {
                    return None;
                }
                Some(SignedIn {
                    kept: true,
                    unasked: true,
                    ..Self::signed().await
                })
            })
        }

        fn totp(
            &self,
            challenge: TotpChallenge,
            code: SecretString,
        ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>> {
            Box::pin(self.flow.totp(challenge, code))
        }

        fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
            self.trusted
                .lock()
                .unwrap()
                .push(pending.fingerprint().to_owned());
            Ok(())
        }

        fn ready<'a>(
            &'a self,
            _client: &'a ClientHandle,
            _target: &'a Target,
            _user: Option<UserId>,
        ) -> StepFuture<'a, bool> {
            Box::pin(async move {
                self.held("ready").await;
                true
            })
        }

        fn connect<'a>(
            &'a self,
            _client: &'a ClientHandle,
            _target: &'a Target,
            signed: SignedIn,
            remembered: bool,
        ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>> {
            self.remembered.lock().unwrap().push(remembered);
            let next = self.connect.lock().unwrap().pop_front();
            Box::pin(async move {
                self.held("connect").await;
                let waiting = signed.unasked;
                match next {
                    Some(connected @ (Connect::Ok | Connect::Next)) => Ok(Connected {
                        has_keychain: true,
                        session: SessionId::new(if matches!(connected, Connect::Next) {
                            2
                        } else {
                            1
                        })
                        .unwrap(),
                        server: "chat.example:443".to_owned(),
                        user: UserId::new(7),
                        user_name: None,
                        token_saved: false,
                        last_channel: None,
                        drafts: Vec::new(),
                        waiting,
                    }),
                    Some(Connect::SignOutPending) => Err(Box::new(Retry {
                        state: signed,
                        error: FlowError::Client(ClientError::BarrierPending),
                    })),
                    Some(Connect::Fail) | None => Err(Box::new(Retry {
                        state: signed,
                        error: FlowError::Client(ClientError::NoRuntime),
                    })),
                }
            })
        }

        fn drop_held(&self, _key: &str, _user: UserId) {}

        fn remove_login<'a>(
            &'a self,
            key: &'a str,
            user: UserId,
            live: bool,
        ) -> StepFuture<'a, Removed> {
            let account = (key.to_owned(), user.get());
            self.kept.lock().unwrap().remove(&account);
            if live {
                self.run_only.lock().unwrap().push(account);
            }
            Box::pin(std::future::ready(Removed::All))
        }

        fn end_run_sessions(&self) -> StepFuture<'_, ()> {
            Box::pin(std::future::ready(()))
        }

        fn end_session<'a>(&'a self, _: &'a Target, _: SignedIn) -> StepFuture<'a, ()> {
            *self.ended.lock().unwrap() += 1;
            Box::pin(std::future::ready(()))
        }

        fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, Removed> {
            let account = (key.to_owned(), user.get());
            self.kept.lock().unwrap().remove(&account);
            self.removed.lock().unwrap().push(account);
            Box::pin(std::future::ready(Removed::All))
        }

        fn forget_accounts<'a>(
            &'a self,
            key: &'a str,
            users: &'a [UserId],
        ) -> StepFuture<'a, Removed> {
            let users: Vec<i64> = users.iter().map(|u| u.get()).collect();
            for &user in &users {
                self.kept.lock().unwrap().remove(&(key.to_owned(), user));
            }
            self.forgotten.lock().unwrap().push((key.to_owned(), users));
            Box::pin(std::future::ready(Removed::All))
        }

        fn health<'a>(&'a self, _: &'a str) -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)> {
            Box::pin(std::future::ready((
                ServerHealth::Unreachable,
                self.info.lock().unwrap().clone(),
            )))
        }

        fn server_icon<'a>(&'a self, _: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>> {
            let icon = self.icon.lock().unwrap().clone();
            Box::pin(std::future::ready(Ok(icon)))
        }

        fn saved_password<'a>(
            &'a self,
            key: &'a str,
            user: UserId,
        ) -> StepFuture<'a, SavedPassword> {
            let found = if *self.locked.lock().unwrap() {
                SavedPassword::Unreadable
            } else {
                self.kept
                    .lock()
                    .unwrap()
                    .get(&(key.to_owned(), user.get()))
                    .map_or(SavedPassword::Missing, |p| {
                        SavedPassword::Found(SecretString::from(p.clone()))
                    })
            };
            Box::pin(std::future::ready(found))
        }

        fn save_password<'a>(
            &'a self,
            key: &'a str,
            user: UserId,
            password: SecretString,
        ) -> StepFuture<'a, bool> {
            use owncord_client::types::ExposeSecret as _;
            if *self.locked.lock().unwrap() {
                return Box::pin(std::future::ready(false));
            }
            self.kept.lock().unwrap().insert(
                (key.to_owned(), user.get()),
                password.expose_secret().to_owned(),
            );
            Box::pin(std::future::ready(true))
        }
    }

    struct Setup {
        backend: ClientConnect,
        steps: Arc<FakeSteps>,
        _client: Client,
    }

    fn setup(cx: &mut TestAppContext, steps: Arc<FakeSteps>) -> Setup {
        setup_over(cx, steps, owncord_client::test_support::saved_profiles())
    }

    fn setup_over(cx: &mut TestAppContext, steps: Arc<FakeSteps>, profiles: ProfileStore) -> Setup {
        // Real runtime threads wake test tasks: allowed once parking is.
        cx.executor().allow_parking();
        let slot = RuntimeSlot::build().unwrap();
        let client = {
            let rt = slot.handle().unwrap();
            let _enter = rt.enter();
            let (engine, outputs) = UnavailableEngine::start();
            Client::start(engine, outputs, ClientTimings::default(), || {}).unwrap()
        };
        cx.update(|cx| Tokio::init(cx, slot));
        let (client_handle, profiles) = (client.handle(), Arc::new(profiles));
        let backend = ClientConnect::with_steps(client_handle, steps.clone() as _, profiles);
        Setup {
            backend,
            steps,
            _client: client,
        }
    }

    /// Runs a step to its result (the steps run on a real runtime).
    fn run(cx: &mut TestAppContext, step: impl FnOnce(&mut App) -> StepTask) -> StepResult {
        let out = Rc::new(RefCell::new(None));
        let o = Rc::clone(&out);
        cx.update(|cx| {
            let task = step(cx);
            cx.spawn(async move |_| *o.borrow_mut() = Some(task.await))
                .detach();
        });
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        loop {
            cx.run_until_parked();
            if let Some(r) = out.borrow_mut().take() {
                return r;
            }
            assert!(Instant::now() < end, "the step did not finish");
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Runs the app until `done`, within 10 seconds.
    fn wait_for(cx: &mut TestAppContext, done: impl Fn(&mut TestAppContext) -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        loop {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            assert!(Instant::now() < end, "it did not happen");
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
    }

    fn request() -> SignInRequest {
        SignInRequest {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            use_saved: false,
            remember: false,
            auto_login: false,
        }
    }

    fn remembering(auto_login: bool) -> SignInRequest {
        SignInRequest {
            remember: true,
            auto_login,
            ..request()
        }
    }

    fn saved_request() -> SignInRequest {
        SignInRequest {
            password: SecretString::from(""),
            use_saved: true,
            remember: true,
            ..request()
        }
    }

    fn nothing_pending(b: &ClientConnect) -> bool {
        b.sign_ins.newest_attempt().nothing_pending()
    }

    /// The code was accepted but the session did not start: the result
    /// says so (the screen returns to the form) and nothing stays pending,
    /// so no further code is sent with a used challenge.
    #[gpui::test]
    fn a_session_that_does_not_start_after_the_code_starts_over(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::Totp], vec![Connect::Fail]),
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::NeedsTotp)
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Err(FailureKind::Session.into())
        );
    }

    /// A busy server keeps the password to send it again; the retry signs
    /// in, and abandoning the wait forgets it.
    #[gpui::test]
    fn a_busy_server_gets_the_same_sign_in_again(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::Busy, Password::SignedIn, Password::Busy],
                vec![Connect::Ok],
            ),
        );
        let busy = Ok(BackendStep::Busy(Some(Duration::from_secs(20))));
        let b = s.backend.clone();
        assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.retry_connect(cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.typed.lock().unwrap(), ["password", "password"]);
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        assert_eq!(run(cx, |cx| b.sign_in(request(), cx)), busy);
        cx.update(|cx| s.backend.abandon(cx));
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.retry_connect(cx)),
            Err(FailureKind::Session.into())
        );
        assert_eq!(s.steps.typed.lock().unwrap().len(), 3);
    }

    /// What a server says about itself with its health names its tab and its
    /// row and gives them its icon; an icon it took away goes, and a server
    /// removed while its icon was fetched gets none.
    #[gpui::test]
    fn a_server_gets_its_own_name_and_icon(cx: &mut TestAppContext) {
        const HASH: &str = "0123456789abcdef";
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let servers = cx.update(|cx| {
            cx.new(|_| {
                let mut list = ServerList::new();
                list.signed_in(&key, &key, SessionId::new(1).unwrap());
                list
            })
        });
        let backend = s.backend.clone().naming(&servers);
        *s.steps.icon.lock().unwrap() = include_bytes!("../assets/icon-32.png").to_vec();
        let says = |icon: &str| {
            *s.steps.info.lock().unwrap() = Some(ServerInfo {
                name: "Friends".into(),
                icon: icon.into(),
                retention: (!icon.is_empty()).then_some(ServerRetention { messages_days: 30 }),
                ..ServerInfo::default()
            });
        };
        let kept = |cx: &mut TestAppContext| {
            cx.read_entity(&servers, |l, _| l.active().unwrap().retention_days)
        };
        let check = |cx: &mut TestAppContext| {
            cx.update(|cx| backend.check_health("chat.example", cx).detach());
        };
        let has = |cx: &mut TestAppContext| cx.update(|cx| ServerPictures::has(&key, HASH, cx));

        says(HASH);
        check(cx);
        wait_for(cx, has);
        let tab = cx.read_entity(&servers, |l, _| l.active().unwrap().name.to_string());
        assert_eq!(tab, "Friends");
        assert_eq!(kept(cx), Some(30), "how long it keeps messages");
        let row = backend.saved_servers().remove(0);
        assert_eq!(
            (row.shown_name(), row.icon.as_deref()),
            ("Friends", Some(HASH))
        );

        says("");
        check(cx);
        wait_for(cx, |cx| !has(cx));
        assert_eq!(backend.saved_servers()[0].icon, None);
        assert_eq!(kept(cx), None, "it no longer says");

        says(HASH);
        let info = s.steps.info.lock().unwrap().clone().unwrap();
        backend.learn("chat.example", &info, &mut cx.to_async());
        cx.update(|cx| backend.forget_server(&key, cx));
        let b = backend.clone();
        // Behind the fetch in the runtime.
        let _ = run(cx, |cx| b.look_up("chat.example", cx));
        assert!(!has(cx));
    }

    /// The user hears how many recovery codes are left, and that the password
    /// they wanted remembered was not saved.
    #[gpui::test]
    fn a_sign_in_says_what_the_user_should_know(cx: &mut TestAppContext) {
        let steps = FakeSteps::new(
            vec![Password::SignedIn, Password::SignedIn],
            vec![Connect::Ok, Connect::Ok, Connect::Ok],
        );
        let s = setup(cx, steps);
        let notes = |cx: &mut TestAppContext, step: &dyn Fn(&mut App) -> StepTask| {
            let Ok(BackendStep::Connected(info)) = run(cx, |cx| step(cx)) else {
                panic!("not connected");
            };
            info.notes
        };
        let b = s.backend.clone();
        assert_eq!(notes(cx, &|cx| b.sign_in(remembering(false), cx)), []);
        *s.steps.locked.lock().unwrap() = true;
        assert_eq!(
            notes(cx, &|cx| b.sign_in(remembering(false), cx)),
            [SignInNote::PasswordNotSaved]
        );
        assert_eq!(b.saved_servers()[0].remembered, None);

        let target = s.steps.target("chat.example").unwrap();
        let signed = cx.foreground_executor().block_test(FakeSteps::signed());
        let signed = SignedIn {
            recovery_codes_remaining: Some(2),
            ..signed
        };
        b.sign_ins.newest_attempt().hold_signed_in(target, signed);
        assert_eq!(
            notes(cx, &|cx| b.retry_connect(cx)),
            [SignInNote::RecoveryCodesLeft(2)]
        );
    }

    /// The question about registrations keeps nothing, and a recovery
    /// stopped by a certificate resumes as a recovery, forgets the password
    /// saved before it and leaves nothing pending.
    #[gpui::test]
    fn a_recovery_resumes_after_the_certificate(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        s.steps
            .account
            .lock()
            .unwrap()
            .extend([Account::Ok, Account::Cert("AA"), Account::Ok]);
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        s.steps
            .kept
            .lock()
            .unwrap()
            .insert((key, 7), "old password".to_owned());
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.look_up("chat.example", cx)),
            Ok(BackendStep::Registrations(_))
        ));
        assert!(nothing_pending(&s.backend));

        let form = RecoverForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            secret: SecretString::from("secret"),
            new_password: SecretString::from("new password"),
            keep: KeepChoice::default(),
        };
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.recover(form, cx)),
            Ok(BackendStep::Certificate(_))
        ));
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.trust_certificate("AA".into(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(
            *s.steps.asked.lock().unwrap(),
            ["server_info", "recover", "recover"]
        );
        assert!(nothing_pending(&s.backend));
        assert!(kept(&s).is_empty(), "the old password is gone");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
        assert_eq!(saved[0].username, "me");
    }

    /// A registration that waits for approval, or is refused, keeps nothing.
    #[gpui::test]
    fn a_registration_without_a_session_keeps_nothing(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        s.steps
            .account
            .lock()
            .unwrap()
            .extend([Account::Ok, Account::Refused]);
        let form = || RegisterForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            invite: None,
            keep: KeepChoice {
                remember: true,
                auto_login: true,
            },
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.register(form(), cx)),
            Ok(BackendStep::PendingApproval)
        );
        assert!(nothing_pending(&s.backend));
        assert!(s.backend.saved_servers().is_empty());
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.register(form(), cx)).is_err());
        assert!(nothing_pending(&s.backend));
    }

    /// The account is made once: while an earlier sign-out still runs only the
    /// session is tried again, never the registration.
    #[gpui::test]
    fn a_registration_is_not_sent_again_while_a_sign_out_runs(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![], vec![Connect::SignOutPending, Connect::Ok]),
        );
        s.steps.account.lock().unwrap().push_back(Account::SignedIn);
        let form = RegisterForm {
            address: "chat.example".to_owned(),
            username: "me".to_owned(),
            password: SecretString::from("password"),
            invite: None,
            keep: KeepChoice {
                remember: true,
                auto_login: true,
            },
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.register(form, cx)),
            Ok(BackendStep::SigningOut)
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.retry_connect(cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.asked.lock().unwrap(), ["register"]);
        assert!(nothing_pending(&s.backend));
        // The boxes of the form behind the dialog count for the new account.
        assert_eq!(kept(&s).len(), 1);
        assert!(s.backend.saved_servers()[0].auto_login);
    }

    /// Edge case: a recovery whose session does not start. The password saved
    /// before it is gone all the same, so no launch sends it.
    #[gpui::test]
    fn a_recovery_without_a_session_forgets_the_old_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok, Connect::Fail]),
        );
        s.steps.account.lock().unwrap().push_back(Account::Ok);
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        assert_eq!(kept(&s).len(), 1);
        let form = RecoverForm {
            address: "chat.example".to_owned(),
            username: "Me".to_owned(),
            secret: SecretString::from("secret"),
            new_password: SecretString::from("new password"),
            keep: KeepChoice::default(),
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.recover(form, cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(kept(&s).is_empty());
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// The password stays pending only while a certificate prompt waits to
    /// resume the step.
    #[gpui::test]
    fn the_password_is_kept_only_for_a_certificate_prompt(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::Fail, Password::Cert("AA")], vec![]),
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Err(FailureKind::Session.into())
        );
        assert!(
            !s.backend.sign_ins.newest_attempt().step_pending(),
            "cleared on failure"
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Certificate(_))
        ));
        assert!(
            s.backend.sign_ins.newest_attempt().step_pending(),
            "kept to resume"
        );
    }

    /// The question before a password pins what it showed and nothing else,
    /// and leaves the attempts alone.
    #[gpui::test]
    fn a_certificate_is_asked_about_before_a_sign_in(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let ask = |cx: &mut TestAppContext| {
            let found = Rc::new(RefCell::new(None));
            let (b, f) = (s.backend.clone(), Rc::clone(&found));
            cx.update(|cx| {
                let task = b.certificate("chat.example", cx);
                cx.spawn(async move |_| *f.borrow_mut() = Some(task.await))
                    .detach();
            });
            wait_for(cx, |_| found.borrow().is_some());
            found.take().unwrap()
        };
        s.steps.account.lock().unwrap().push_back(Account::Ok);
        assert_eq!(ask(cx), None, "trusted");
        let shown = |host: &str, fingerprint: &str| CertPrompt {
            host: host.to_owned().into(),
            fingerprint: fingerprint.to_owned().into(),
            previous: None,
        };
        let mut last = shown("", "");
        for (other, trusted) in [("BB", false), ("host", false), ("", true)] {
            s.steps
                .account
                .lock()
                .unwrap()
                .push_back(Account::Cert("AA"));
            let prompt = ask(cx).expect("a prompt");
            assert_eq!(prompt.fingerprint.as_ref(), "AA");
            let given = match other {
                "BB" => shown(&prompt.host, "BB"),
                "host" => shown("other.example", "AA"),
                _ => prompt.clone(),
            };
            last = prompt;
            let b = s.backend.clone();
            let step = run(cx, |cx| b.trust_offered(&given, cx));
            assert_eq!(step == Ok(BackendStep::Trusted), trusted);
        }
        assert_eq!(*s.steps.trusted.lock().unwrap(), ["AA"]);
        let b = s.backend.clone();
        let again = run(cx, |cx| b.trust_offered(&last, cx));
        assert_eq!(again, Err(FailureKind::Certificate.into()), "once");
        assert!(nothing_pending(&s.backend));
        assert!(s.steps.typed.lock().unwrap().is_empty());
    }

    /// Trust pins only the certificate the prompt showed; a different
    /// fingerprint pins nothing and drops the pending sign-in.
    #[gpui::test]
    fn only_the_certificate_shown_is_trusted(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![
                    Password::Cert("AA"),
                    Password::Cert("AA"),
                    Password::SignedIn,
                ],
                vec![Connect::Ok],
            ),
        );
        let b = s.backend.clone();
        let Ok(BackendStep::Certificate(prompt)) = run(cx, |cx| b.sign_in(request(), cx)) else {
            panic!("a certificate prompt");
        };
        assert_eq!(prompt.fingerprint.as_ref(), "AA");
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.trust_certificate("BB".into(), cx)),
            Err(FailureKind::Certificate.into())
        );
        assert!(s.steps.trusted.lock().unwrap().is_empty());
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Certificate(_))
        ));
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.trust_certificate("AA".into(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(*s.steps.trusted.lock().unwrap(), ["AA"]);
        assert!(nothing_pending(&s.backend));
    }

    /// A server saved by a sign-in remembers the account, and removing it
    /// clears that account's keychain entries.
    #[gpui::test]
    fn the_token_outlives_the_run_only_with_remember(cx: &mut TestAppContext) {
        let passwords = vec![Password::SignedIn, Password::SignedIn];
        let s = setup(
            cx,
            FakeSteps::new(passwords, vec![Connect::Ok, Connect::Ok]),
        );
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(request(), cx)).is_ok());
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        assert_eq!(*s.steps.remembered.lock().unwrap(), [false, true]);
    }

    /// Edge case: the list of servers cannot be saved (a newer version wrote
    /// its file). Nothing could remove a remembered sign-in later, so it
    /// lasts for this run, and the user hears that.
    #[gpui::test]
    fn without_a_saved_list_the_sign_in_lasts_this_run(cx: &mut TestAppContext) {
        let steps = FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]);
        let s = setup_over(cx, steps, ProfileStore::new(None));
        let b = s.backend.clone();
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx))
        else {
            panic!("not connected");
        };
        assert!(info.notes.contains(&SignInNote::PasswordNotSaved));
        assert_eq!(*s.steps.remembered.lock().unwrap(), [false]);
        assert!(kept(&s).is_empty());
        assert_eq!(s.backend.saved_servers()[0].remembered, None);
    }

    #[gpui::test]
    fn a_log_out_left_over_is_removed_at_the_next_start(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let user = UserId::new(7).unwrap();
        let key = s.backend.profiles.add("Chat", "chat.example").unwrap();
        s.backend.profiles.leave(&key, user, Parts::SIGN_IN);
        let b = s.backend.clone();
        cx.update(|cx| b.retry_removals(cx));
        wait_for(cx, |_| s.backend.profiles.leftovers().is_empty());
        assert_eq!(*s.steps.removed.lock().unwrap(), [(key, 7)]);
    }

    /// Edge case: a second sign-in starts while the first is still running.
    /// Each keeps its own pending state, and the next step goes on with the
    /// newest.
    #[gpui::test]
    fn a_newer_attempt_does_not_share_state_with_the_older(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let older = s.backend.sign_ins.new_attempt();
        older.set_saved_from(UserId::new(1));
        let newer = s.backend.sign_ins.new_attempt();
        newer.set_saved_from(UserId::new(2));
        assert_eq!(older.saved_from(), UserId::new(1));
        assert_eq!(
            s.backend.sign_ins.newest_attempt().saved_from(),
            UserId::new(2)
        );
        cx.update(|cx| s.backend.abandon(cx));
        assert_eq!(older.saved_from(), UserId::new(1));
    }

    #[gpui::test]
    fn a_step_that_still_runs_keeps_its_state(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(Vec::new(), Vec::new()));
        let attempt = s.backend.sign_ins.new_attempt();
        attempt.set_saved_from(UserId::new(1));
        let running = s.backend.sign_ins.hold_step();
        cx.update(|cx| s.backend.abandon(cx));
        cx.update(|cx| (s.backend.letting_go())(cx));
        assert_eq!(attempt.saved_from(), UserId::new(1));
        drop(running);
        cx.update(|cx| s.backend.abandon(cx));
        assert_eq!(attempt.saved_from(), None);
    }

    /// A sign-in that waits to connect ends its session when the wait is
    /// given up, and one that cannot connect does so by itself.
    #[gpui::test]
    fn a_sign_in_that_does_not_connect_ends_its_session(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::SignOutPending, Connect::Fail],
            ),
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::SigningOut)
        ));
        cx.update(|cx| s.backend.abandon(cx));
        wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 1);
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::NotConnected(_))
        ));
        assert_eq!(*s.steps.ended.lock().unwrap(), 2);
        assert!(nothing_pending(&s.backend));
    }

    /// A sign-in that waits to connect when its screen goes ends its session.
    #[gpui::test]
    fn a_waiting_sign_in_that_is_let_go_ends_its_session(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::SignOutPending]),
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::SigningOut)
        ));
        cx.update(|cx| (s.backend.letting_go())(cx));
        wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 1);
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.retry_connect(cx)).is_err());
    }

    /// Starts a sign-in, cancels it while `step` runs and lets the step go
    /// on: whether the cancel was in time, and the answer.
    fn cancelled_during(
        cx: &mut TestAppContext,
        s: &Setup,
        step: &'static str,
    ) -> (bool, StepResult) {
        let release = s.steps.hold(step);
        let b = s.backend.clone();
        let task = cx.update(|cx| b.sign_in(remembering(true), cx));
        wait_for(cx, |_| s.steps.held.lock().unwrap().is_empty());
        let in_time = cx.update(|cx| s.backend.cancel(cx));
        drop(release);
        (in_time, run(cx, |_| task))
    }

    /// A sign-in cancelled on its way signs nobody in: the session the
    /// server made ends, and nothing of it is saved. Once its session starts
    /// it goes on as if nothing was asked.
    #[gpui::test]
    fn a_cancelled_sign_in_leaves_nothing_behind(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![
                    Password::SignedIn,
                    Password::SignedIn,
                    Password::Totp,
                    Password::SignedIn,
                    Password::SignedIn,
                ],
                vec![Connect::SignOutPending, Connect::Ok],
            ),
        );
        let gone = (true, Err(FailureKind::Session.into()));
        assert_eq!(cancelled_during(cx, &s, "password"), gone);
        assert_eq!(*s.steps.ended.lock().unwrap(), 1);
        assert_eq!(cancelled_during(cx, &s, "ready"), gone);
        assert_eq!(*s.steps.ended.lock().unwrap(), 2);
        assert!(s.steps.remembered.lock().unwrap().is_empty());

        // A question that waits goes too, and the next sign-in is its own.
        assert_eq!(cancelled_during(cx, &s, "password"), gone);
        assert!(nothing_pending(&s.backend));
        assert!(s.backend.saved_servers().is_empty());
        assert!(s.steps.kept.lock().unwrap().is_empty());

        // Too late while it connects; in time again while it waits for a
        // sign-out.
        let (in_time, answer) = cancelled_during(cx, &s, "connect");
        assert!(!in_time);
        assert_eq!(answer, Ok(BackendStep::SigningOut));
        assert!(cx.update(|cx| s.backend.cancel(cx)));
        wait_for(cx, |_| *s.steps.ended.lock().unwrap() == 3);
        assert!(s.backend.saved_servers().is_empty());

        let (in_time, answer) = cancelled_during(cx, &s, "connect");
        assert!(!in_time);
        assert!(matches!(answer, Ok(BackendStep::Connected(_))));
        assert_eq!(s.backend.saved_servers().len(), 1);
        assert_eq!(s.steps.kept.lock().unwrap().len(), 1);
    }

    /// The Edit Server dialog's address of another server: the username goes
    /// along, the password saved for the old one does not, and is removed.
    #[gpui::test]
    fn a_server_moved_to_another_address_starts_anew(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        let old = s.backend.saved_servers().remove(0);
        assert!(old.remembered.is_some() && old.auto_login);

        let edit = |cx: &mut TestAppContext, key: &str, name: &str, address: &str| {
            cx.update(|cx| s.backend.edit_server(key, name, address, cx))
        };
        let same = edit(cx, &old.key, "Friends", &old.address).unwrap();
        assert_eq!(same, old.key);
        let named = s.backend.saved_servers().remove(0);
        assert_eq!(named.shown_name(), "Friends");
        assert_eq!(named.remembered, old.remembered, "a new name keeps it all");

        let new = edit(cx, &old.key, "Friends", "other.example").unwrap();
        assert_ne!(new, old.key);
        wait_for(cx, |_| !s.steps.forgotten.lock().unwrap().is_empty());
        let forgotten = s.steps.forgotten.lock().unwrap().clone();
        assert_eq!(forgotten, [(old.key.clone(), vec![7])]);
        let saved = s.backend.saved_servers();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            (saved[0].key.as_str(), saved[0].username.as_str()),
            (new.as_str(), "me")
        );
        assert!(saved[0].accounts.is_empty() && saved[0].remembered.is_none());
        assert!(!saved[0].auto_login);
    }

    /// The password was to be remembered and could not be saved: the token
    /// does not stay in the keychain either.
    #[gpui::test]
    fn a_password_that_is_not_saved_leaves_no_token_behind(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        *s.steps.locked.lock().unwrap() = true;
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        let key = s.backend.saved_servers()[0].key.clone();
        assert_eq!(*s.steps.run_only.lock().unwrap(), [(key, 7)]);
    }

    #[gpui::test]
    fn removing_a_saved_server_clears_its_accounts(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        let saved = s.backend.saved_servers();
        assert_eq!(saved.len(), 1);
        let key = saved[0].key.clone();
        assert_eq!(saved[0].accounts, [UserId::new(7).unwrap()]);

        let b = s.backend.clone();
        cx.update(|cx| b.forget_server(&key, cx));
        let end = Instant::now() + Duration::from_secs(10);
        let (_tx, rx) = sync_channel::<()>(1);
        while s.steps.forgotten.lock().unwrap().is_empty() {
            assert!(Instant::now() < end, "the keychain step did not run");
            cx.run_until_parked();
            let _ = rx.recv_timeout(Duration::from_millis(5));
        }
        assert_eq!(*s.steps.forgotten.lock().unwrap(), [(key, vec![7])]);
        assert!(s.backend.saved_servers().is_empty());
        assert!(s.backend.client.live_sign_ins() == 0);
    }

    /// Log out forgets this account's saved password and Auto connect
    /// and ends the session; edge case: a second press (the session is no
    /// longer live) changes nothing.
    #[gpui::test]
    fn log_out_forgets_the_saved_sign_in_once(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx))
        else {
            panic!("not connected");
        };
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(7));
        assert!(saved[0].auto_login);
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].key, key);
        assert_eq!(saved[0].remembered, None);
        assert!(!saved[0].auto_login);
        assert!(s.backend.client.live_sign_ins() == 0);
        // The server stays in the list; a second press finds nothing.
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
        cx.run_until_parked();
    }

    /// Edge case: another account's saved password for the same server is
    /// not this log out's to forget.
    #[gpui::test]
    fn log_out_keeps_another_accounts_saved_sign_in(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        let Ok(BackendStep::Connected(info)) = run(cx, |cx| b.sign_in(remembering(true), cx))
        else {
            panic!("not connected");
        };
        s.backend
            .profiles
            .set_login(&key, UserId::new(9), true)
            .unwrap();
        let b = s.backend.clone();
        cx.update(|cx| b.log_out(info.session, cx));
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(9));
        assert!(saved[0].auto_login);
        assert!(s.backend.client.live_sign_ins() == 0);
        cx.run_until_parked();
    }

    fn finish(
        cx: &mut TestAppContext,
        b: &ClientConnect,
        work: impl Future<Output = ()> + Send + 'static,
    ) {
        let step = async move {
            work.await;
            Err(FailureKind::Session.into())
        };
        let _ = run(cx, |cx| b.spawn(cx, step));
    }

    /// The remembered password follows a password change, unless a log out
    /// came first: then the new one must not stay behind.
    #[gpui::test]
    fn a_new_password_is_remembered_until_a_log_out(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(remembering(true), cx));
        let Ok(BackendStep::Connected(info)) = step else {
            panic!("not connected");
        };
        let hooks = b.account_hooks(info.session).unwrap();
        let h = Arc::clone(&hooks);
        finish(cx, &b, async move {
            h.password_changed(&SecretString::from("changed")).await;
            h.username_changed("me.too").await;
        });
        let passwords: Vec<_> = kept(&s).into_iter().map(|(_, p)| p).collect();
        assert_eq!(passwords, ["changed"]);
        let saved = b.saved_servers().remove(0);
        assert_eq!(
            (saved.username.as_str(), saved.auto_login),
            ("me.too", true)
        );

        finish(cx, &b, async move {
            // Signing out everywhere ends this sign-in as a log out does.
            hooks.signed_out().await;
            hooks.password_changed(&SecretString::from("late")).await;
        });
        assert_eq!(b.saved_servers()[0].remembered, None);
        assert!(kept(&s).iter().all(|(_, p)| p != "late"));
        assert!(b.account_hooks(info.session).is_none());
    }

    #[gpui::test]
    fn a_deleted_account_leaves_its_server_and_says_so_once(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn, Password::Fail], vec![Connect::Ok]),
        );
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(remembering(true), cx));
        let Ok(BackendStep::Connected(info)) = step else {
            panic!("not connected");
        };
        let hooks = b.account_hooks(info.session).unwrap();
        assert!(!b.account_deleted());
        finish(cx, &b, async move { hooks.deleted().await });
        assert!(b.account_deleted());
        let saved = b.saved_servers().remove(0);
        assert_eq!((saved.remembered, saved.auto_login), (None, false));
        assert!(saved.username.is_empty() && saved.accounts.is_empty());
        let forgotten = s.steps.forgotten.lock().unwrap().clone();
        assert_eq!(forgotten, [("chat.example".to_owned(), vec![7])]);
        let _ = run(cx, |cx| b.sign_in(request(), cx));
        assert!(!b.account_deleted(), "the next attempt clears it");
    }

    fn kept(s: &Setup) -> Vec<((String, i64), String)> {
        let mut v: Vec<_> = s.steps.kept.lock().unwrap().clone().into_iter().collect();
        v.sort();
        v
    }

    /// Remember password keeps the password only once the session started,
    /// a later sign-in can use it without typing, and clearing the tick box
    /// forgets it. Auto connect is handed out once per run.
    #[gpui::test]
    fn a_remembered_password_signs_in_until_the_box_is_cleared(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![
                    Password::Totp,
                    Password::SignedIn,
                    Password::SignedIn,
                    Password::SignedIn,
                ],
                vec![Connect::Fail, Connect::Ok, Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::NeedsTotp)
        );
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.verify_totp(SecretString::from("123456"), cx)),
            Ok(BackendStep::NotConnected(FailureKind::Session))
        );
        assert!(kept(&s).is_empty(), "no session, nothing remembered");
        assert!(nothing_pending(&s.backend));
        assert!(s.backend.launch_servers().is_empty());

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
        let saved = s.backend.saved_servers();
        assert_eq!(saved[0].remembered, UserId::new(7));
        assert!(saved[0].auto_login);
        assert!(
            nothing_pending(&s.backend),
            "the password left with the session"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert_eq!(
            s.steps.typed.lock().unwrap().last().map(String::as_str),
            Some("password"),
            "the saved password was sent"
        );
        assert!(
            !s.backend.saved_servers()[0].auto_login,
            "Auto connect was not ticked this time"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(request(), cx)),
            Ok(BackendStep::Connected(_))
        ));
        assert!(kept(&s).is_empty(), "a cleared box forgets the password");
        assert_eq!(s.backend.saved_servers()[0].remembered, None);
    }

    /// While the server still accepts the kept session, a saved sign-in sends
    /// no password: the remembered one stays, Auto connect follows the box,
    /// and a cleared Remember box forgets it.
    #[gpui::test]
    fn a_kept_session_signs_in_without_the_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn],
                vec![Connect::Ok, Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let sign_in = |cx: &mut TestAppContext, request| {
            let b = s.backend.clone();
            let step = run(cx, |cx| b.sign_in(request, cx));
            assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
            assert!(nothing_pending(&s.backend));
        };
        sign_in(cx, remembering(false));
        s.steps
            .sessions
            .lock()
            .unwrap()
            .extend([Session::Live, Session::Live]);

        sign_in(
            cx,
            SignInRequest {
                auto_login: true,
                ..saved_request()
            },
        );
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
        let saved = s.backend.saved_servers();
        assert_eq!(
            (saved[0].remembered, saved[0].auto_login),
            (UserId::new(7), true)
        );

        sign_in(
            cx,
            SignInRequest {
                remember: false,
                ..saved_request()
            },
        );
        assert!(kept(&s).is_empty(), "a cleared box forgets the password");
        assert_eq!(s.backend.saved_servers()[0].remembered, None);
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");
    }

    /// Without an answer about the kept session the password stays home: a
    /// server that cannot be reached ends the attempt, a certificate prompt
    /// and a busy server ask about the same session again. Only a session
    /// the server ended falls back to the saved password.
    #[gpui::test]
    fn an_unanswered_kept_session_never_sends_the_password(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok, Connect::Ok],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        s.steps.sessions.lock().unwrap().extend([
            Session::Unreachable,
            Session::Cert("AA"),
            Session::Busy,
        ]);

        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::Unreachable(Unreached::Down).into())
        );
        assert!(nothing_pending(&s.backend));

        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert!(matches!(step, Ok(BackendStep::Certificate(_))), "{step:?}");
        let b = s.backend.clone();
        let step = run(cx, |cx| b.trust_certificate("AA".into(), cx));
        assert_eq!(step, Ok(BackendStep::Busy(Some(Duration::from_secs(20)))));
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

        let b = s.backend.clone();
        let step = run(cx, |cx| b.retry_connect(cx));
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        assert_eq!(
            s.steps.typed.lock().unwrap().len(),
            2,
            "the session had ended"
        );
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);
    }

    /// Edge case: a kept session that meets its own running sign-out. The
    /// retry asks about it again instead of connecting with it, and nothing
    /// is remembered that the sign-out removed.
    #[gpui::test]
    fn a_kept_session_that_is_signing_out_is_not_used(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn],
                vec![Connect::Ok, Connect::SignOutPending, Connect::Ok],
            ),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(false), cx)).is_ok());
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert_eq!(step, Ok(BackendStep::SigningOut));

        s.steps.kept.lock().unwrap().clear();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.retry_connect(cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert_eq!(s.steps.connect.lock().unwrap().len(), 1, "not connected");
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1, "typed once");

        // The sign-out finished while the sign-in connected.
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let key = s.backend.saved_servers()[0].key.clone();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(saved_request(), cx));
        assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// UI-46: coming back to a server uses the kept session and changes
    /// nothing that was remembered. Once that session is over, only a
    /// remembered password is sent; without one the user is asked.
    #[gpui::test]
    fn coming_back_keeps_the_sign_in_choices(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok; 3],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let back = |cx: &mut TestAppContext| {
            let (b, key) = (s.backend.clone(), key.clone());
            run(cx, |cx| b.come_back(&key, UserId::new(7), cx))
        };
        let b = s.backend.clone();
        assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        for typed in [1, 2] {
            let step = back(cx);
            assert!(matches!(step, Ok(BackendStep::Connected(_))), "{step:?}");
            assert_eq!(s.steps.typed.lock().unwrap().len(), typed);
            let saved = &s.backend.saved_servers()[0];
            assert_eq!((saved.remembered, saved.auto_login), (UserId::new(7), true));
            assert_eq!(kept(&s), [((key.clone(), 7), "password".to_owned())]);
        }

        s.backend.profiles.set_login(&key, None, false).unwrap();
        assert_eq!(back(cx), Err(FailureKind::SignInAgain.into()));
        assert_eq!(s.steps.typed.lock().unwrap().len(), 2, "nothing sent");
        assert!(nothing_pending(&s.backend));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.come_back("gone:443", UserId::new(7), cx)),
            Err(FailureKind::SignInAgain.into())
        );
    }

    /// Closing a server's session keeps the server and its sign-in; removing
    /// the server takes both away.
    #[gpui::test]
    fn a_closed_server_stays_saved_and_a_removed_one_goes(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::SignedIn, Password::SignedIn],
                vec![Connect::Ok, Connect::Next],
            ),
        );
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let session = SessionId::new(1).unwrap();
        let sign_in = |cx: &mut TestAppContext| {
            let b = s.backend.clone();
            assert!(run(cx, |cx| b.sign_in(remembering(true), cx)).is_ok());
        };
        sign_in(cx);
        cx.update(|cx| s.backend.close_server(session, cx));
        cx.run_until_parked();
        assert!(s.backend.client.live_sign_ins() == 0);
        assert_eq!(s.backend.saved_servers()[0].remembered, UserId::new(7));
        assert_eq!(kept(&s), [((key, 7), "password".to_owned())]);

        sign_in(cx);
        let session = SessionId::new(2).unwrap();
        cx.update(|cx| s.backend.remove_server(session, cx));
        cx.run_until_parked();
        assert!(s.backend.client.live_sign_ins() == 0);
        assert!(s.backend.saved_servers().is_empty());
    }

    #[derive(Default)]
    struct TakenBack(std::sync::Mutex<Vec<Arc<str>>>);

    impl owncord_client::platform::Notifier for TakenBack {
        fn show(&self, _: owncord_client::platform::Notice) {}
        fn withdraw(&self, _: &owncord_client::platform::NoticeTag) {}
        fn withdraw_server(&self, server: &Arc<str>) {
            self.0.lock().unwrap().push(Arc::clone(server));
        }
    }

    /// Edge case: nobody signed in to it in this run.
    #[gpui::test]
    fn a_removed_server_takes_its_notices_along(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let taken = Arc::new(TakenBack::default());
        let notifier = Arc::clone(&taken);
        cx.update(|cx| crate::alerts::install(notifier, cx));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        cx.update(|cx| s.backend.forget_server("other.example", cx));
        assert!(taken.0.lock().unwrap().is_empty(), "not in the list");
        cx.update(|cx| s.backend.forget_server(&key, cx));
        assert_eq!(*taken.0.lock().unwrap(), [Arc::from(key)]);
    }

    /// What the user chose for a server goes with it, and nothing else does.
    #[gpui::test]
    fn a_removed_server_takes_its_choices_along(cx: &mut TestAppContext) {
        use owncord_client::notify::Level;
        use owncord_client::types::ChannelId;

        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let volumes = Arc::new(owncord_client::PeerVolumeStore::default());
        s.backend.client.set_peer_volumes(Arc::clone(&volumes));
        let models = cx.update(|cx| {
            cx.new(|cx| {
                owncord_viewmodel::ViewModels::new(
                    cx,
                    owncord_viewmodel::TimeZone::UTC,
                    Rc::new(|_| {}),
                )
            })
        });
        cx.update(|cx| crate::server_choices::follow(&models, cx));
        let (levels, layout) =
            models.read_with(cx, |m, _| (m.notify_levels.clone(), m.layout.clone()));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        let (channel, user) = (ChannelId::new(3).unwrap(), UserId::new(7).unwrap());
        let quiet = owncord_client::PeerSound {
            muted: true,
            ..owncord_client::PeerSound::DEFAULT
        };
        for server in [key.as_str(), "other.example"] {
            levels.update(cx, |l, cx| {
                l.set_server_level(server, Some(Level::All), cx);
                l.mute(server, channel, None, cx);
            });
            layout.update(cx, |l, _| l.close_welcome(server, "Welcome!"));
            volumes.server(server).set(user, quiet);
        }
        let kept = |server: &str, cx: &mut TestAppContext| {
            let level = levels.read_with(cx, |l, _| {
                l.choices().server_level(server).is_some() || !l.mutes(server).is_empty()
            });
            let closed = layout.read_with(cx, |l, _| l.welcome_closed(server, "Welcome!"));
            [level, closed, !volumes.server(server).all().is_empty()]
        };
        cx.update(|cx| s.backend.forget_server(&key, cx));
        assert_eq!(kept(&key, cx), [false; 3]);
        assert_eq!(kept("other.example", cx), [true; 3]);
    }

    /// A certificate accepted while signed in is pinned as it was shown; a
    /// session that is gone by then is left alone.
    #[gpui::test]
    fn a_certificate_accepted_while_signed_in_is_pinned(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let pending = owncord_testserver::pending_cert("chat.example:443", "BB", Some("AA"));
        let session = SessionId::new(1).unwrap();
        cx.update(|cx| s.backend.trust_for_session(session, pending, cx));
        // It runs on real runtime threads, outside the test clock.
        let end = Instant::now() + Duration::from_secs(10);
        while s.steps.trusted.lock().unwrap().is_empty() && Instant::now() < end {
            std::thread::yield_now();
        }
        assert_eq!(*s.steps.trusted.lock().unwrap(), ["BB"]);
    }

    /// A saved password that is gone fails the sign-in without sending
    /// anything and stops the server claiming one; the launch sign-in is
    /// handed out once.
    #[gpui::test]
    fn a_missing_saved_password_asks_for_it(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![]));
        let key = s.backend.profiles.add("", "chat.example").unwrap();
        s.backend
            .profiles
            .remember(&key, "chat.example", "me", UserId::new(7), 0)
            .unwrap();
        s.backend
            .profiles
            .set_login(&key, UserId::new(7), true)
            .unwrap();
        assert_eq!(s.backend.launch_servers(), std::slice::from_ref(&key));
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(s.steps.typed.lock().unwrap().is_empty());
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
    }

    /// A failed password step with Remember ticked keeps nothing; a saved
    /// password the server refuses is forgotten so no later launch sends
    /// it again; a keyring that does not answer changes nothing.
    #[gpui::test]
    fn refused_or_unreadable_saved_passwords(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(
                vec![Password::Fail, Password::SignedIn, Password::Refused],
                vec![Connect::Ok],
            ),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Err(FailureKind::Session.into())
        );
        assert!(
            nothing_pending(&s.backend),
            "the password left with the failure"
        );

        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(true), cx)),
            Ok(BackendStep::Connected(_))
        ));
        *s.steps.locked.lock().unwrap() = true;
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::Keychain.into())
        );
        let saved = s.backend.saved_servers();
        assert_eq!(
            (saved[0].remembered, saved[0].auto_login),
            (UserId::new(7), true)
        );
        assert_eq!(kept(&s).len(), 1, "a locked keyring keeps the password");

        *s.steps.locked.lock().unwrap() = false;
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(saved_request(), cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(kept(&s).is_empty(), "a refused password is forgotten");
        let saved = s.backend.saved_servers();
        assert_eq!((saved[0].remembered, saved[0].auto_login), (None, false));
        assert!(nothing_pending(&s.backend));
        assert!(s.backend.launch_servers().is_empty());
    }

    /// A saved server that signs in at launch.
    fn to_launch(s: &Setup) -> String {
        let profiles = &s.backend.profiles;
        let key = profiles.add("", "chat.example").unwrap();
        let user = UserId::new(7);
        profiles
            .remember(&key, "chat.example", "me", user, 5)
            .unwrap();
        profiles.set_login(&key, user, true).unwrap();
        key
    }

    /// Runs `other` while the launch of the server waits in `step`; the
    /// answers of the launch and of `other`.
    fn during_launch(
        cx: &mut TestAppContext,
        s: &Setup,
        step: &'static str,
        other: impl FnOnce(&ClientConnect, &str, &mut App) -> StepTask,
    ) -> (Option<StepResult>, StepResult) {
        let key = to_launch(s);
        let release = s.steps.hold(step);
        let done = Rc::new(RefCell::new(None));
        let d = Rc::clone(&done);
        cx.update(|cx| {
            let launch = s.backend.launch(&key, cx);
            cx.spawn(async move |_| *d.borrow_mut() = Some(launch.await))
                .detach();
        });
        wait_for(cx, |_| s.steps.held.lock().unwrap().is_empty());
        let task = cx.update(|cx| other(&s.backend, &key, cx));
        // Once its session starts, `other` waits for the launch.
        let mut release = Some(release);
        if step == "connect" {
            release.take();
        }
        let answer = run(cx, |_| task);
        drop(release);
        wait_for(cx, |_| done.borrow().is_some());
        let launched = done.borrow_mut().take().unwrap();
        (launched, answer)
    }

    /// A server that gives no answer at launch gets its session with the
    /// token kept, which waits for it; nothing says it connected. Without a
    /// token there is nothing to wait with.
    #[gpui::test]
    fn a_launch_does_not_wait_for_a_server_that_is_away(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        let key = to_launch(&s);
        let launch = |cx: &mut TestAppContext, s: &Setup| {
            let backend = s.backend.clone();
            let key = key.clone();
            run(cx, |cx| {
                let launch = backend.launch(&key, cx);
                cx.background_executor()
                    .spawn(async move { launch.await.unwrap() })
            })
        };
        s.steps
            .sessions
            .lock()
            .unwrap()
            .extend([Session::Unreachable, Session::Unreachable]);
        assert_eq!(
            launch(cx, &s),
            Err(FailureKind::Unreachable(Unreached::Down).into())
        );

        *s.steps.has_token.lock().unwrap() = true;
        let Ok(BackendStep::Connected(info)) = launch(cx, &s) else {
            panic!("the session starts");
        };
        assert!(info.waiting);
        assert_eq!(s.backend.saved_servers()[0].last_connected, Some(5));
        assert!(s.steps.typed.lock().unwrap().is_empty());
    }

    /// A server that is there but says nothing is not waited for either.
    #[gpui::test]
    fn a_launch_gives_a_silent_server_a_few_seconds(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        let key = to_launch(&s);
        *s.steps.has_token.lock().unwrap() = true;
        let _silent = s.steps.hold("session");
        let backend = s.backend.clone();
        let answer = run(cx, |cx| {
            let launch = backend.launch(&key, cx);
            cx.background_executor()
                .spawn(async move { launch.await.unwrap() })
        });
        assert!(matches!(answer, Ok(BackendStep::Connected(i)) if i.waiting));
    }

    /// The user signs in to a server the launch still works on: theirs goes
    /// on and the other leaves nothing behind.
    #[gpui::test]
    fn the_user_takes_over_from_a_launch(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let (launched, answer) =
            during_launch(cx, &s, "session", |b, _, cx| b.sign_in(request(), cx));
        assert_eq!(launched, None);
        assert!(matches!(answer, Ok(BackendStep::Connected(_))));
        assert_eq!(*s.steps.typed.lock().unwrap(), ["password"]);
    }

    /// Too late to take over: the session of the launch is the one there is.
    #[gpui::test]
    fn a_session_of_the_launch_that_starts_already_stays(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let (launched, answer) =
            during_launch(cx, &s, "connect", |b, key, cx| b.come_back(key, None, cx));
        assert!(matches!(launched, Some(Ok(BackendStep::Connected(_)))));
        let key = SharedString::from("chat.example");
        assert_eq!(answer, Ok(BackendStep::OpenAlready(key)));
        assert!(s.steps.typed.lock().unwrap().is_empty());
    }

    /// A server removed while the launch signs in to it does not come back.
    #[gpui::test]
    fn a_server_removed_during_the_launch_stays_away(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let (launched, _) = during_launch(cx, &s, "session", |b, key, cx| {
            b.forget_server(key, cx);
            gpui::Task::ready(Err(FailureKind::Session.into()))
        });
        assert_eq!(launched, None);
        assert!(s.backend.saved_servers().is_empty());

        // Also when its session starts already.
        let s = setup(cx, FakeSteps::new(vec![], vec![Connect::Ok]));
        s.steps.sessions.lock().unwrap().push_back(Session::Live);
        let _ = during_launch(cx, &s, "connect", |b, key, cx| {
            b.forget_server(key, cx);
            gpui::Task::ready(Err(FailureKind::Session.into()))
        });
        wait_for(cx, |_| s.backend.client.live_sign_ins() == 0);
        assert!(s.backend.saved_servers().is_empty());
    }

    /// A server the user signs in to while the launch waits for its next try
    /// is theirs: the launch does not come after it.
    #[gpui::test]
    fn a_launch_leaves_a_server_that_was_taken_over(cx: &mut TestAppContext) {
        let s = setup(cx, FakeSteps::new(vec![Password::Totp], vec![]));
        let key = to_launch(&s);
        let b = s.backend.clone();
        let step = run(cx, |cx| b.sign_in(request(), cx));
        assert_eq!(step, Ok(BackendStep::NeedsTotp));
        let done = Rc::new(RefCell::new(None));
        let d = Rc::clone(&done);
        cx.update(|cx| {
            let launch = b.launch(&key, cx);
            cx.spawn(async move |_| *d.borrow_mut() = Some(launch.await))
                .detach();
        });
        wait_for(cx, |_| done.borrow().is_some());
        assert_eq!(done.take(), Some(None));
        assert_eq!(s.steps.typed.lock().unwrap().len(), 1);
    }

    /// The saved password belongs to the saved username: another username
    /// gets nothing from the keychain.
    #[gpui::test]
    fn a_saved_password_is_only_for_its_username(cx: &mut TestAppContext) {
        let s = setup(
            cx,
            FakeSteps::new(vec![Password::SignedIn], vec![Connect::Ok]),
        );
        s.backend.profiles.add("", "chat.example").unwrap();
        let b = s.backend.clone();
        assert!(matches!(
            run(cx, |cx| b.sign_in(remembering(false), cx)),
            Ok(BackendStep::Connected(_))
        ));
        let other = SignInRequest {
            username: "someone".to_owned(),
            ..saved_request()
        };
        let b = s.backend.clone();
        assert_eq!(
            run(cx, |cx| b.sign_in(other, cx)),
            Err(FailureKind::SavedPasswordGone.into())
        );
        assert!(s.steps.typed.lock().unwrap().len() == 1, "nothing was sent");
        assert_eq!(kept(&s).len(), 1, "and nothing was forgotten");
    }
    #[test]
    fn import_rows_mark_each_offered_server() {
        let server = |key: &str| SavedServer {
            key: key.into(),
            address: key.into(),
            name: key.into(),
            username: String::new(),
            last_connected: None,
            accounts: Vec::new(),
            remembered: None,
            auto_login: false,
            external_content: None,
            own_name: String::new(),
            icon: None,
            epoch: None,
        };
        let offered = [server("a"), server("b"), server("c")];
        let done = import_rows(&offered, &["a".into()], &["b".into()]);
        let states: Vec<_> = done
            .rows
            .iter()
            .map(|(s, st)| (s.key.to_string(), *st))
            .collect();
        assert_eq!(
            states,
            vec![
                ("a".into(), ImportRowState::AlreadyHere),
                ("b".into(), ImportRowState::Imported),
                ("c".into(), ImportRowState::Skipped),
            ]
        );
        assert_eq!(done.count(ImportRowState::Imported), 1);
    }
    #[test]
    fn only_pin_issues_mark_the_import_short() {
        assert!(!pins_missed(&[]));
        assert!(!pins_missed(&[(
            ImportPart::Servers,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::CertPins,
            ImportIssue::Unreadable
        )]));
        assert!(pins_missed(&[(
            ImportPart::PeerPins,
            ImportIssue::NotSaved
        )]));
    }
}
