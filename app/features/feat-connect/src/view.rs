//! The sign-in screen. Its look follows the current client's sign-in form
//! (J3vb/OwnCord `Client/src/styles/login.css`: `.form-container`,
//! `.form-logo`, `.form-label`, `.form-input`, `.btn-primary`,
//! `.error-banner`, `.totp-*`) without the background animations, which
//! would draw frames while idle (B7). The saved-server list and the logo
//! follow `docs/design.md` UI-01, the code step UI-02 and the certificate
//! prompt UI-03.

use std::hash::{BuildHasher as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, KeyBinding, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, actions, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::flow::SecretStore;
use owncord_client::platform::server_key_of;
use owncord_client::types::{ChannelId, SecretString, SessionId};
use owncord_client::{ProfileError, SavedServer, ServerHealth};
use owncord_ui::chrome::TopBar;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::import_card::{self, ImportCard};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, CertificateCard, CheckBox, FieldEvent, Key, MenuItem, OcLogo, OnChoice,
    OverlayHost, Reveal, ServerIcon, Text, TextField, Theme, Toast, ToastKind, UserText, streamer,
};
use owncord_viewmodel::{
    ComeBack, DraftKey, OnConnect, Route, RouteKind, TimeZone, ViewModels, local_time,
};

use crate::backend::NoteToast;
use crate::backend::{
    BackendStep, ConnectBackend, ImportRowState, ImportServer, KeepChoice, RecoverForm,
    RegisterForm, SavedFileNotice, SignInRequest, SignedInfo, StepFailure, StepTask,
};
use crate::flow::{ConnectFlow, Job, Next, Stage, normalized_code};
use crate::recover::RecoverDialog;
use crate::register::RegisterDialog;
use crate::servers::{RemoveServerDialog, ServerDialog};
use certificate_question::CertificateQuestion;

mod certificate_question;
mod code_step;

actions!(
    connect,
    [
        /// Leaves the code form for the sign-in form.
        CancelTotp
    ]
);

/// The key context of the sign-in screen.
pub const CONNECT_CONTEXT: &str = "ConnectScreen";

/// Registers the screen's key bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CancelTotp, Some(CONNECT_CONTEXT))]);
}

/// The dialog over the form that runs steps of its own.
#[derive(Clone)]
enum Dialog {
    Register(Entity<RegisterDialog>),
    Recover(Entity<RecoverDialog>),
}

/// The sign-in screen.
pub struct ConnectView {
    flow: ConnectFlow,
    host: TextField,
    username: TextField,
    password: TextField,
    code: TextField,
    backend: Rc<dyn ConnectBackend>,
    models: Entity<ViewModels>,
    overlay: Entity<OverlayHost>,
    cert: Option<Entity<CertificateCard>>,
    dialog: Option<Dialog>,
    /// The address and username a registration or recovery was sent with; the
    /// dialog's fields may have changed since.
    sent: (SharedString, SharedString),
    /// The address [`ConnectBackend::look_up`] last asked.
    looked_up: String,
    servers: Vec<SavedServer>,
    selected: Option<String>,
    /// The Remember password and Auto connect tick boxes.
    remember: bool,
    auto_login: bool,
    /// Where a remembered sign-in is kept, once asked, and that question.
    store: Option<SecretStore>,
    store_asked: Option<Task<()>>,
    notices: Vec<SavedFileNotice>,
    /// The wait before the next try at a busy server.
    step: Option<Task<()>>,
    question: CertificateQuestion,
    /// Shows the form's error in a window too low for the form.
    reveal: Reveal,
    /// The server the launch opened while the user signed in there: shown
    /// once its tab is there.
    opening: Option<SharedString>,
    /// Counts the steps started: only the newest one's answer is shown.
    job: u64,
    /// Sends six typed digits once no more is typed.
    code_wait: Option<Task<()>>,
    /// The last health answer per saved server key (UI-01).
    health: std::collections::HashMap<String, ServerHealth>,
    _health_checks: Task<()>,
    /// The current client's saved servers, once read (UI-34).
    import_offer: Vec<ImportServer>,
    import_card: ImportCard,
    /// Whether the sign-in screen was the route at the last change.
    shown: bool,
    _import_read: Task<()>,
    _subscriptions: Vec<Subscription>,
}

/// The most a wait for a busy server is stretched, so clients refused
/// together do not come back together.
const BUSY_JITTER_MS: u64 = 1000;

/// Health checks every 15 s for the first minute, then every minute (as
/// the current client's `healthSchedule.ts`).
const HEALTH_FAST: std::time::Duration = std::time::Duration::from_secs(15);
const HEALTH_FAST_FOR: std::time::Duration = std::time::Duration::from_secs(60);
const HEALTH_SLOW: std::time::Duration = std::time::Duration::from_secs(60);
/// How long typing must rest before six digits are sent by themselves.
const CODE_PAUSE: std::time::Duration = std::time::Duration::from_millis(400);
/// An answer slower than this shows the slow colour.
const SLOW_ANSWER: std::time::Duration = std::time::Duration::from_millis(500);

impl ConnectView {
    /// The screen over `backend`, writing the new session into `models`.
    pub fn new(
        backend: Rc<dyn ConnectBackend>,
        models: Entity<ViewModels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = TextField::new(Text::new(Key::HostPlaceholder), false, window, cx)
            .sensitive(window, cx);
        let username = TextField::new(Text::new(Key::UsernameLabel), false, window, cx);
        let password = TextField::new(Text::new(Key::PasswordLabel), true, window, cx);
        let code = TextField::new(Text::new(Key::TotpPlaceholder), false, window, cx);
        let on_form = |this: &mut Self, ev, window: &mut Window, cx: &mut Context<Self>| match ev {
            FieldEvent::Submit => this.submit(window, cx),
            FieldEvent::Changed => this.question.typing = true,
        };
        let mut subs = vec![
            host.subscribe(window, cx, on_form),
            username.subscribe(window, cx, on_form),
            password.subscribe(window, cx, on_form),
            host.on_blur(window, cx, Self::address_left),
            username.on_blur(window, cx, Self::field_left),
            password.on_blur(window, cx, Self::field_left),
            code.subscribe(window, cx, |this, ev, window, cx| match ev {
                FieldEvent::Submit => this.submit_code(window, cx),
                FieldEvent::Changed => this.code_changed(window, cx),
            }),
        ];
        let navigator = models.read(cx).navigator.clone();
        subs.push(
            cx.observe_in(&navigator, window, |this, navigator, window, cx| {
                let shown = navigator.read(cx).main().kind() == RouteKind::Connect;
                let again = shown && !this.shown;
                this.shown = shown;
                if again {
                    this.shown_again(window, cx);
                }
            }),
        );
        let shown = navigator.read(cx).main().kind() == RouteKind::Connect;
        host.focus(window, cx);
        subs.push(cx.observe_in(&navigator, window, |this, _, window, cx| {
            this.follow_route(window, cx);
        }));
        cx.defer_in(window, Self::follow_route);
        let servers = backend.saved_servers();
        let notices = backend.saved_file_notices();
        let list = models.read(cx).servers.clone();
        subs.push(cx.observe(&list, |this, _, cx| {
            this.show_opening(cx);
            cx.notify();
        }));
        subs.push(cx.on_release(|this: &mut Self, cx| {
            // Nobody answers a code or a prompt now.
            (this.backend.letting_go())(cx);
        }));
        Self {
            flow: ConnectFlow::new(),
            host,
            username,
            password,
            code,
            backend,
            models,
            overlay: cx.new(OverlayHost::new),
            cert: None,
            dialog: None,
            sent: Default::default(),
            looked_up: String::new(),
            servers,
            selected: None,
            remember: false,
            store: None,
            store_asked: None,
            auto_login: false,
            notices,
            step: None,
            question: CertificateQuestion::default(),
            reveal: Reveal::default(),
            opening: None,
            job: 0,
            health: std::collections::HashMap::new(),
            code_wait: None,
            _health_checks: Self::check_health_now_and_then(cx),
            import_offer: Vec::new(),
            import_card: ImportCard::Hidden,
            shown,
            _import_read: Self::read_import_offer(cx),
            _subscriptions: subs,
        }
    }

    /// Asks every saved server how it is, now and then on the schedule,
    /// one at a time, while the screen lives.
    fn check_health_now_and_then(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut waited = std::time::Duration::ZERO;
            loop {
                let Ok(Some(servers)) = this.update(cx, |v, _| {
                    // Behind a server's chat nobody sees the answers.
                    v.shown.then(|| {
                        v.servers
                            .iter()
                            .map(|s| (s.key.clone(), s.address.clone()))
                            .collect::<Vec<_>>()
                    })
                }) else {
                    return;
                };
                for (key, address) in servers {
                    let Ok(check) = this.update(cx, |v, cx| v.backend.check_health(&address, cx))
                    else {
                        return;
                    };
                    let health = check.await;
                    if this
                        .update(cx, |v, cx| {
                            v.heard(key, health, cx);
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                let pause = if waited < HEALTH_FAST_FOR {
                    HEALTH_FAST
                } else {
                    HEALTH_SLOW
                };
                waited += pause;
                cx.background_executor().timer(pause).await;
            }
        })
    }

    /// Reads the current client's servers once; the card opens by itself
    /// on a first start with no saved servers (UI-34).
    fn read_import_offer(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let Ok(read) = this.update(cx, |v, cx| v.backend.import_offer(cx)) else {
                return;
            };
            let offer = read.await;
            this.update(cx, |v, cx| {
                let first_start = v.servers.is_empty() && !v.backend.import_answered();
                if first_start && !offer.is_empty() {
                    v.import_card = ImportCard::Offer;
                }
                v.import_offer = offer;
                cx.notify();
            })
            .ok();
        })
    }

    /// What the import card shows.
    pub fn import_card(&self) -> &ImportCard {
        &self.import_card
    }

    /// The servers the import offers.
    pub fn import_offer(&self) -> &[ImportServer] {
        &self.import_offer
    }

    /// The link under Add Server: the offer again.
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        if !self.import_offer.is_empty() {
            self.import_card = ImportCard::Offer;
            cx.notify();
        }
    }

    /// Not now: the card closes and does not open by itself again.
    pub fn decline_import(&mut self, cx: &mut Context<Self>) {
        self.backend.decline_import();
        self.import_card = ImportCard::Hidden;
        cx.notify();
    }

    /// Import: the servers join the list and the card shows the result.
    pub fn import_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() {
            return;
        }
        let Some(done) = self.backend.import_now(cx) else {
            self.import_card = ImportCard::Hidden;
            cx.notify();
            return;
        };
        self.servers = self.backend.saved_servers();
        let first = done
            .rows
            .iter()
            .find(|(_, s)| *s == ImportRowState::Imported)
            .map(|(s, _)| s.key.to_string());
        // Only an untouched form takes the first imported server.
        let untouched = self.host.value(cx).is_empty() && self.username.value(cx).is_empty();
        if self.selected.is_none()
            && untouched
            && let Some(key) = first
        {
            self.pick_server(&key, window, cx);
        }
        // The new rows get their health line now, not at the next round.
        for (server, state) in &done.rows {
            if *state == ImportRowState::Imported {
                self.check_one(server.key.to_string(), server.address.to_string(), cx);
            }
        }
        self.import_card = ImportCard::Done(done);
        cx.notify();
    }

    /// A server answered, or did not; it may have said its name too.
    fn heard(&mut self, key: String, health: ServerHealth, cx: &mut Context<Self>) {
        self.health.insert(key, health);
        self.servers = self.backend.saved_servers();
        cx.notify();
    }

    /// The screen is kept while a server is open, and the saved servers
    /// may have changed meanwhile (an import in Settings, Log out).
    fn shown_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.servers = self.backend.saved_servers();
        if self.import_card == ImportCard::Offer && self.backend.import_answered() {
            self.import_card = ImportCard::Hidden;
        }
        // Settings read the current client again, and an import takes what
        // was read last: the card must list the same servers.
        self._import_read = Self::read_import_offer(cx);
        // The checks stopped while the screen was not shown.
        self._health_checks = Self::check_health_now_and_then(cx);
        // A question that came while another server was shown.
        if self.cert.is_none() {
            self.show_stage(window, cx);
        }
        // Typing goes on at once, say after a log out.
        if self.dialog.is_none() && self.flow.stage() == &Stage::Form {
            self.focus_form(window, cx);
        }
        cx.notify();
    }

    /// The first field left to fill in takes the keyboard.
    fn focus_form(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = if self.host.value(cx).is_empty() {
            &self.host
        } else if self.username.value(cx).is_empty() {
            &self.username
        } else {
            &self.password
        };
        field.focus(window, cx);
    }

    /// A server that was not trusted may be so now: its row asks again.
    fn check_untrusted(&mut self, cx: &mut Context<Self>) {
        let servers = self.servers.iter();
        let untrusted: Vec<_> = servers
            .filter(|s| self.health.get(&s.key) == Some(&ServerHealth::Untrusted))
            .map(|s| (s.key.clone(), s.address.clone()))
            .collect();
        for (key, address) in untrusted {
            self.check_one(key, address, cx);
        }
    }

    fn check_one(&mut self, key: String, address: String, cx: &mut Context<Self>) {
        let check = self.backend.check_health(&address, cx);
        cx.spawn(async move |this, cx| {
            let health = check.await;
            this.update(cx, |v, cx| {
                v.heard(key, health, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Done: the result card closes.
    pub fn close_import(&mut self, cx: &mut Context<Self>) {
        self.import_card = ImportCard::Hidden;
        cx.notify();
    }

    /// The health line and dot colour of a saved server.
    pub fn health_line(&self, key: &str) -> Option<SharedString> {
        match self.health.get(key)? {
            ServerHealth::Up { online, latency } => {
                let ms = Text::new(Key::ServerLatency)
                    .arg("ms", latency.as_millis().to_string())
                    .resolve();
                Some(match online {
                    Some(n) => format!(
                        "{} \u{00B7} {ms}",
                        Text::new(Key::ServerOnline)
                            .arg("count", n.to_string())
                            .resolve()
                    )
                    .into(),
                    None => ms,
                })
            }
            ServerHealth::Degraded => Some(Text::new(Key::ServerDegraded).resolve()),
            ServerHealth::Unreachable => Some(Text::new(Key::ServerUnreachable).resolve()),
            ServerHealth::NeedsAppUpdate => Some(Text::new(Key::ServerNeedsAppUpdate).resolve()),
            ServerHealth::NeedsServerUpdate => {
                Some(Text::new(Key::ServerNeedsServerUpdate).resolve())
            }
            ServerHealth::Untrusted => Some(Text::new(Key::ServerUntrusted).resolve()),
        }
    }

    /// The state machine (tests).
    pub fn flow(&self) -> &ConnectFlow {
        &self.flow
    }

    /// Whether the server `key` is still in the list.
    pub(crate) fn is_saved(&self, key: &str) -> bool {
        self.backend.saved_servers().iter().any(|s| s.key == key)
    }

    /// The saved servers shown (tests).
    pub fn saved_servers(&self) -> &[SavedServer] {
        &self.servers
    }

    /// The server picked from the list, if any.
    pub fn selected_server(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The address and username fields (tests).
    pub fn form_values(&self, cx: &App) -> (SharedString, SharedString) {
        (self.host.value(cx), self.username.value(cx))
    }

    /// Picks a saved server: its address and username fill the form and
    /// the password field takes the focus.
    pub fn pick_server(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() {
            return;
        }
        let Some(server) = self.servers.iter().find(|s| s.key == key).cloned() else {
            return;
        };
        // A code asked for by the server before is not for this one.
        self.leave_code_step(window, cx);
        self.question.typing = false;
        self.host.set_value(server.address.clone(), window, cx);
        self.username.set_value(server.username.clone(), window, cx);
        self.password.clear_password(window, cx);
        self.remember = server.remembered.is_some();
        self.auto_login = server.auto_login;
        self.check_store(cx);
        if server.username.is_empty() {
            self.username.focus(window, cx);
        } else {
            self.password.focus(window, cx);
        }
        self.selected = Some(server.key);
        cx.notify();
    }

    /// Does what this screen was opened for, once it shows and no step of a
    /// sign-in runs: signs in to a server (UI-46, UI-47), adds one or takes
    /// an invite. A code that is asked for meanwhile is let go.
    fn follow_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        let free = matches!(self.flow.stage(), Stage::Form | Stage::Totp);
        if navigator.read(cx).main() != Route::Connect || !free {
            return;
        }
        // Nobody observes the wish itself, so taking it notifies nobody.
        let Some(wish) = navigator.update(cx, |n, _| n.take_on_connect()) else {
            return;
        };
        if !self.goes_before_code(&wish, window, cx) {
            return;
        }
        if self.dialog.is_some() {
            self.dialog_gone(window, cx);
        }
        self.close_prompts(cx);
        self.flow.clear_error();
        self.servers = self.backend.saved_servers();
        match wish {
            OnConnect::SignIn(to) => self.sign_in_to(&to, window, cx),
            OnConnect::AddServer => self.open_add_server(window, cx),
            OnConnect::Invite(invite) => {
                self.backend.vouch(&invite);
                let host = invite.host.as_ref().map_or("", |h| h.as_str());
                let key = server_key_of(host);
                let saved = self
                    .servers
                    .iter()
                    .find(|s| key.as_ref().is_some_and(|k| k.as_str() == s.key))
                    .filter(|s| !s.accounts.is_empty());
                // Someone with an account there needs no second one.
                if let Some(key) = saved.map(|s| s.key.clone()) {
                    self.pick_server(&key, window, cx);
                } else {
                    self.show_register(host, invite.code.as_str(), window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Picks a saved server and signs in with what is kept for it.
    fn sign_in_to(&mut self, to: &ComeBack, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_open_server(Some(&to.server), cx) {
            return;
        }
        self.pick_server(&to.server, window, cx);
        let known = self
            .servers
            .iter()
            .any(|s| *s.key == *to.server && (to.user.is_some() || !s.accounts.is_empty()));
        if known && !self.sign_in_blocked() && self.flow.start(Job::SignIn) {
            let task = self.backend.come_back(&to.server, to.user, cx);
            self.run(task, window, cx);
        }
    }

    /// Shows the server `key` when it is signed in to already.
    fn show_open_server(&self, key: Option<&str>, cx: &mut Context<Self>) -> bool {
        let models = self.models.read(cx);
        let Some(session) = key.and_then(|k| models.session_of(k, cx)) else {
            return false;
        };
        let navigator = models.navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_server(session) {
                cx.notify();
            }
        });
        true
    }

    fn show_opening(&mut self, cx: &mut Context<Self>) {
        if self.opening.is_some() && self.show_open_server(self.opening.as_deref(), cx) {
            self.opening = None;
        }
    }

    /// Why `username` cannot sign in to the server `key` now: it is open as
    /// someone else, and a server has one session.
    fn open_as_another(&self, key: Option<&str>, username: &str, cx: &App) -> Option<SharedString> {
        let servers = self.models.read(cx).servers.read(cx);
        let entry = (servers.entries().iter())
            .find(|e| e.session.is_some() && key == Some(e.key.as_ref()))?;
        // The name it signed in with; the tab has the display name.
        let saved = self.backend.saved_servers();
        let saved = saved.iter().find(|s| key == Some(s.key.as_str()))?;
        let user = Some(saved.username.as_str()).filter(|u| !u.is_empty())?;
        let username = username.trim();
        if username.is_empty() || username.eq_ignore_ascii_case(user) {
            return None;
        }
        Some(
            Text::new(Key::ErrorOpenAsAnother)
                .arg("server", UserText::new(entry.name.to_string()).0)
                .arg("user", UserText::new(user.to_owned()).0)
                .resolve(),
        )
    }

    /// Closes the dialog and shows the server at `address` when it is signed
    /// in to already: a server has one session.
    fn leaves_for_open_server(&mut self, address: &str, cx: &mut Context<Self>) -> bool {
        let key = server_key_of(address);
        if !self.show_open_server(key.as_ref().map(|k| k.as_str()), cx) {
            return false;
        }
        self.dialog = None;
        self.close_prompts(cx);
        self.backend.abandon(cx);
        cx.notify();
        true
    }

    /// The user does something here: no server of the launch takes this
    /// screen's place.
    fn in_use(&self, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        // Nothing draws by it: no notify.
        navigator.update(cx, |n, _| n.use_connect());
    }

    /// A click on a saved server: one that is signed in to is shown, one
    /// with a remembered login is signed in to, another one is picked for
    /// the form. A sign-in to another server ends.
    fn click_server(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.in_use(cx);
        if self.show_open_server(Some(key), cx) || !self.go_on_with(key, window, cx) {
            return;
        }
        let remembered = self.servers.iter().find(|s| s.key == key);
        let user = remembered.and_then(|s| s.remembered);
        if user.is_some() {
            let server = key.into();
            self.sign_in_to(&ComeBack { server, user }, window, cx);
        } else {
            self.pick_server(key, window, cx);
            self.ask_certificate(window, cx);
        }
    }

    /// The user is done with the address field: a saved server typed there
    /// counts as picked, and its certificate is asked about before a
    /// password is typed.
    pub fn address_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.value(cx);
        // A dialog took the focus, or a step runs.
        if self.overlay.read(cx).depth() > 0 || self.flow.stage() != &Stage::Form {
            return;
        }
        let key = server_key_of(&host);
        let saved = (self.servers.iter())
            .find(|s| key.as_ref().is_some_and(|k| k.as_str() == s.key))
            .filter(|s| self.selected.as_deref() != Some(s.key.as_str()));
        if let Some(server) = saved.cloned() {
            let username = self.username.value(cx);
            if username.trim().is_empty() {
                self.username.set_value(server.username.clone(), window, cx);
            }
            // A box the user ticked already stays.
            self.remember |= server.remembered.is_some();
            self.auto_login |= server.auto_login;
            self.check_store(cx);
            self.selected = Some(server.key);
            cx.notify();
        }
        if host.trim() != self.question.address.as_ref() {
            self.ask_certificate(window, cx);
        } else {
            self.field_left(window, cx);
        }
    }

    /// The server the user came from: the active one of those signed in to.
    fn way_back(&self, cx: &App) -> Option<(SessionId, SharedString)> {
        let entry = self.models.read(cx).servers.read(cx).active()?;
        Some((entry.session?, entry.name.to_string().into()))
    }

    /// The Remember password and Auto connect tick boxes (tests).
    pub fn login_choices(&self) -> (bool, bool) {
        (self.remember, self.auto_login)
    }

    /// Ticks or clears Remember password; clearing it clears Auto connect.
    pub fn set_remember(&mut self, on: bool, cx: &mut Context<Self>) {
        self.remember = on;
        self.auto_login &= on;
        self.check_store(cx);
        cx.notify();
    }

    /// Once something is to be remembered: asks where that is kept, until
    /// there is a place for it.
    fn check_store(&mut self, cx: &mut Context<Self>) {
        let known = self.store.is_some_and(|s| s != SecretStore::Nowhere);
        if self.remember && !known && self.store_asked.is_none() {
            let answer = self.backend.secret_store(cx);
            self.take_store(answer, false, cx);
        }
    }

    /// Keeps remembered sign-ins in a file from now on (UI-153).
    pub fn keep_in_files(&mut self, cx: &mut Context<Self>) {
        let answer = self.backend.keep_in_files(cx);
        self.take_store(answer, true, cx);
    }

    fn take_store(
        &mut self,
        answer: Task<Option<SecretStore>>,
        chosen: bool,
        cx: &mut Context<Self>,
    ) {
        self.store_asked = Some(cx.spawn(async move |me, cx| {
            let store = answer.await;
            me.update(cx, |v, cx| {
                v.store_asked = None;
                v.store = store;
                if chosen && matches!(store, None | Some(SecretStore::Nowhere)) {
                    Toast::new(ToastKind::Error, Text::new(Key::NoStoreFailed)).show(cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Ticks or clears Auto connect; ticking it ticks Remember password.
    pub fn set_auto_login(&mut self, on: bool, cx: &mut Context<Self>) {
        self.auto_login = on;
        self.remember |= on;
        self.check_store(cx);
        cx.notify();
    }

    /// Turns Auto connect on or off for a saved server (row menu).
    pub fn set_server_auto_login(&mut self, key: &str, on: bool, cx: &mut Context<Self>) {
        let now = self.backend.set_auto_login(key, on);
        // Another server may have lost it.
        self.servers = self.backend.saved_servers();
        if self.selected.as_deref() == Some(key) {
            self.auto_login = now;
            self.remember |= now;
            self.check_store(cx);
        }
        cx.notify();
    }

    /// Whether a sign-in now would use the saved password: the field is
    /// empty and the form still names the picked server and its account.
    pub fn uses_saved_password(&self, cx: &App) -> bool {
        let Some(server) = self
            .selected
            .as_deref()
            .and_then(|k| self.servers.iter().find(|s| s.key == k))
        else {
            return false;
        };
        server.remembered.is_some()
            && self.password.value(cx).is_empty()
            && self.host.value(cx).trim() == server.address.trim()
            && self.username.value(cx).trim() == server.username
    }

    /// Opens the Add Server dialog.
    pub fn open_add_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() {
            return;
        }
        self.show_server_dialog(None, window, cx);
    }

    /// Opens the Edit Server dialog for the saved server `key`.
    pub fn open_edit_server(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let server = self.servers.iter().find(|s| s.key == key).cloned();
        if !self.flow.is_busy() && server.is_some() {
            self.show_server_dialog(server, window, cx);
        }
    }

    fn show_server_dialog(
        &mut self,
        edits: Option<SavedServer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.in_use(cx);
        let me = cx.entity().downgrade();
        let dialog = cx.new(|cx| ServerDialog::new(me, edits.as_ref(), window, cx));
        let on_dismiss = self.refocus_on_dismiss(cx);
        self.overlay.update(cx, |o, cx| {
            o.push(dialog.clone().into(), Some(on_dismiss), window, cx);
        });
        // The overlay took the focus; the name field gets it.
        let name = dialog.read(cx).name_field();
        name.focus(window, cx);
    }

    /// The Add Server dialog's submit: adds, closes the dialog and picks
    /// the new server.
    ///
    /// # Errors
    ///
    /// Why the list refused it; the dialog stays open.
    pub fn add_server(
        &mut self,
        name: &str,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), ProfileError> {
        let key = self.backend.add_server(name, address)?;
        self.close_dialog(window, cx);
        self.servers = self.backend.saved_servers();
        self.pick_server(&key, window, cx);
        self.ask_certificate(window, cx);
        Ok(())
    }

    /// The Edit Server dialog's submit: saves and closes the dialog. The
    /// form follows when it holds that server.
    ///
    /// # Errors
    ///
    /// Why the list refused it; the dialog stays open.
    pub fn edit_server(
        &mut self,
        key: &str,
        name: &str,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), ProfileError> {
        let now = self.backend.edit_server(key, name, address, cx)?;
        self.close_dialog(window, cx);
        self.servers = self.backend.saved_servers();
        if now != key {
            self.health.remove(key);
            self.server_gone(key, window, cx);
        }
        if let Some(server) = self.servers.iter().find(|s| s.key == now) {
            let address = server.address.clone();
            self.check_one(now.clone(), address, cx);
        }
        // A new name leaves the code that is asked for as it is.
        if self.selected.as_deref() == Some(key) && self.flow.stage() == &Stage::Form {
            self.pick_server(&now, window, cx);
            self.ask_certificate(window, cx);
        }
        Ok(())
    }

    /// Asks before `key` leaves the list.
    pub fn ask_remove_server(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.is_busy() {
            return;
        }
        let Some(server) = self.servers.iter().find(|s| s.key == key) else {
            return;
        };
        let (me, key, name) = (
            cx.entity().downgrade(),
            server.key.clone(),
            SharedString::from(server.shown_name().to_owned()),
        );
        self.in_use(cx);
        let dialog = cx.new(|_| RemoveServerDialog::new(me, key, name));
        let on_dismiss = self.refocus_on_dismiss(cx);
        self.overlay.update(cx, |o, cx| {
            o.push(dialog.into(), Some(on_dismiss), window, cx);
        });
    }

    /// The remove confirmation: the server leaves the list; the form keeps
    /// what it holds.
    pub fn remove_server(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.server_gone(key, window, cx);
        self.backend.forget_server(key, cx);
        self.servers = self.backend.saved_servers();
        if self.selected.as_deref() == Some(key) {
            self.selected = None;
        }
        self.close_dialog(window, cx);
    }

    /// An overlay dismiss (Escape, outside click) that gives the focus back
    /// to the form, as [`Self::close_dialog`] does.
    fn refocus_on_dismiss(&self, cx: &mut Context<Self>) -> owncord_ui::overlay::OnDismiss {
        let me = cx.entity().downgrade();
        Box::new(move |window: &mut Window, cx: &mut App| {
            let me = me.clone();
            window.defer(cx, move |window, cx| {
                me.update(cx, |v, cx| v.focus_step(window, cx)).ok();
            });
        })
    }

    /// Whether a saved file that did not load keeps sign-in off.
    fn sign_in_blocked(&self) -> bool {
        self.notices.iter().any(SavedFileNotice::blocks_sign_in)
    }

    /// Closes the top dialog and gives the focus back to the form.
    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.update(cx, |o, cx| o.close_top(cx));
        self.focus_step(window, cx);
        cx.notify();
    }

    /// The client, for a dialog's own questions.
    pub(crate) fn backend(&self) -> &Rc<dyn ConnectBackend> {
        &self.backend
    }

    /// The register dialog shown, if any (tests).
    pub fn register_dialog(&self) -> Option<Entity<RegisterDialog>> {
        match &self.dialog {
            Some(Dialog::Register(d)) => Some(d.clone()),
            _ => None,
        }
    }

    /// The account recovery dialog shown, if any (tests).
    pub fn recover_dialog(&self) -> Option<Entity<RecoverDialog>> {
        match &self.dialog {
            Some(Dialog::Recover(d)) => Some(d.clone()),
            _ => None,
        }
    }

    /// The link under the form: the register dialog (UI-44).
    pub fn open_register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host.value(cx);
        self.show_register(&host, "", window, cx);
    }

    fn show_register(
        &mut self,
        host: &str,
        invite: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.flow.stage() != &Stage::Form || self.dialog.is_some() || self.sign_in_blocked() {
            return;
        }
        let me = cx.entity();
        let dialog = cx.new(|cx| RegisterDialog::new(&me, host, invite, window, cx));
        self.open_dialog(Dialog::Register(dialog), window, cx);
    }

    /// The link under the form: the account recovery dialog (UI-45), for
    /// the server the form names.
    pub fn open_recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.stage() != &Stage::Form || self.dialog.is_some() || self.sign_in_blocked() {
            return;
        }
        let host = SharedString::from(self.host.value(cx).trim().to_owned());
        if host.is_empty() {
            self.flow.show_error(Key::HostRequired);
            self.host.focus(window, cx);
            cx.notify();
            return;
        }
        let (me, username) = (cx.entity(), self.username.value(cx));
        let dialog = cx.new(|cx| RecoverDialog::new(&me, host, username.trim(), window, cx));
        self.open_dialog(Dialog::Recover(dialog), window, cx);
    }

    fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        self.flow.clear_error();
        let view = match &dialog {
            Dialog::Register(d) => d.clone().into(),
            Dialog::Recover(d) => d.clone().into(),
        };
        let me = cx.entity().downgrade();
        let on_dismiss = Box::new(move |window: &mut Window, cx: &mut App| {
            me.update(cx, |v, cx| v.dialog_gone(window, cx)).ok();
        });
        self.overlay
            .update(cx, |o, cx| o.push(view, Some(on_dismiss), window, cx));
        self.dialog = Some(dialog);
        self.in_use(cx);
        self.refocus(window, cx);
        cx.notify();
    }

    /// The focus goes to the dialog, or to the form without one.
    fn refocus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = match &self.dialog {
            Some(Dialog::Register(d)) => d.read(cx).first_field(cx),
            Some(Dialog::Recover(d)) => d.read(cx).first_field(cx),
            None => self.host.clone(),
        };
        field.focus(window, cx);
    }

    /// Closes what lies over the dialog, or over the form without one.
    fn close_prompts(&self, cx: &mut Context<Self>) {
        let base = usize::from(self.dialog.is_some());
        self.overlay.update(cx, |o, cx| {
            while o.depth() > base {
                o.close_top(cx);
            }
        });
    }

    /// The dialog's Cancel.
    pub(crate) fn cancel_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flow.is_busy() {
            self.dialog_gone(window, cx);
        }
    }

    /// The dialog closed (Cancel, Escape, a click beside it): what it typed
    /// goes with it.
    fn dialog_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.close_prompts(cx);
        self.backend.abandon(cx);
        self.flow.clear_error();
        self.refocus(window, cx);
        cx.notify();
    }

    /// Closes the dialog and signs in from the form instead, to `host` as
    /// `username`. The flow's error, if any, shows there.
    pub(crate) fn sign_in_instead(
        &mut self,
        host: &SharedString,
        username: &SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog = None;
        self.close_prompts(cx);
        self.host.set_value(host.clone(), window, cx);
        self.username.set_value(username.clone(), window, cx);
        self.password.clear_password(window, cx);
        // A password saved before may not be the account's any more.
        self.selected = None;
        self.password.focus(window, cx);
        cx.notify();
    }

    /// Asks the server at `address` how it takes registrations, before the
    /// register form goes out.
    pub(crate) fn look_up(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leaves_for_open_server(address, cx) && self.flow.start(Job::Register) {
            address.clone_into(&mut self.looked_up);
            let task = self.backend.look_up(address, cx);
            self.run(task, window, cx);
        }
    }

    /// Sends the register form.
    pub(crate) fn register(
        &mut self,
        form: RegisterForm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.leaves_for_open_server(&form.address, cx) && self.flow.start(Job::Register) {
            self.sent = (form.address.clone().into(), form.username.clone().into());
            let task = self.backend.register(form, cx);
            self.run(task, window, cx);
        }
    }

    /// What the two boxes on the form say, for a dialog that sends to
    /// `address`: nothing when the form is about another server.
    pub(crate) fn keep_choice_for(&self, address: &str, cx: &App) -> KeepChoice {
        let form = server_key_of(&self.host.value(cx));
        if form.is_some() && form == server_key_of(address) {
            self.keep_choice()
        } else {
            KeepChoice::default()
        }
    }

    /// What the two boxes on the form say.
    fn keep_choice(&self) -> KeepChoice {
        KeepChoice {
            remember: self.remember,
            auto_login: self.remember && self.auto_login,
        }
    }

    /// Sends the account recovery form.
    pub(crate) fn recover(
        &mut self,
        form: RecoverForm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.leaves_for_open_server(&form.address, cx) && self.flow.start(Job::Recover) {
            self.sent = (form.address.clone().into(), form.username.clone().into());
            let task = self.backend.recover(form, cx);
            self.run(task, window, cx);
        }
    }

    /// Replaces the code field's text (tests).
    pub fn set_code_for_test(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.code.set_value(code.to_owned(), window, cx);
    }

    /// Fills in the address, username and password (tests).
    pub fn fill_form_for_test(
        &mut self,
        [host, username, password]: [&str; 3],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.host.set_value(host.to_owned(), window, cx);
        self.username.set_value(username.to_owned(), window, cx);
        self.password.set_value(password.to_owned(), window, cx);
    }

    /// The certificate prompt shown, if any (tests).
    pub fn certificate_card(&self) -> Option<Entity<CertificateCard>> {
        self.cert.clone()
    }

    /// Submits the sign-in form (Enter in a field, or the button).
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sign_in_blocked() {
            return;
        }
        let host = self.host.value(cx);
        let key = server_key_of(&host);
        let username = self.username.value(cx);
        if let Some(words) = self.open_as_another(key.as_ref().map(|k| k.as_str()), &username, cx) {
            self.flow.show_words(words);
            self.password.clear_password(window, cx);
            cx.notify();
            return;
        }
        if self.show_open_server(key.as_ref().map(|k| k.as_str()), cx) {
            return;
        }
        let keep = self.keep_choice();
        let password = self.password.value(cx);
        let use_saved = self.uses_saved_password(cx);
        // The saved password counts as filled in for the form's check.
        let checked: &str = if use_saved { "saved" } else { &password };
        if !self.flow.submit(&host, &username, checked) {
            self.focus_wrong_field(window, cx);
            self.reveal.ask();
            cx.notify();
            return;
        }
        let request = SignInRequest {
            address: host.trim().to_owned(),
            username: username.trim().to_owned(),
            password: SecretString::from(password.to_string()),
            use_saved,
            remember: keep.remember,
            auto_login: keep.auto_login,
        };
        let task = self.backend.sign_in(request, cx);
        self.run(task, window, cx);
    }

    /// The field the form's error is about takes the keyboard.
    fn focus_wrong_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let field = match self.flow.error() {
            Some(Key::HostRequired | Key::HostInvalid) => &self.host,
            Some(Key::UsernameRequired) => &self.username,
            Some(Key::PasswordRequired) => &self.password,
            _ => return,
        };
        field.focus(window, cx);
    }

    fn submit_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.code_wait = None;
        let code = self.code.value(cx);
        let sent = normalized_code(&code).unwrap_or_default();
        if !self.flow.submit_totp(&code) {
            cx.notify();
            return;
        }
        let task = self.backend.verify_totp(SecretString::from(sent), cx);
        self.run(task, window, cx);
    }

    /// UI-02: a 6-digit code submits by itself after the sixth digit; a
    /// recovery code waits for Enter or Verify.
    fn code_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.code.value(cx);
        self.code_wait = None;
        let six_digits = normalized_code(&typed).is_some_and(|c| c.len() == 6);
        if self.flow.stage() != &Stage::Totp || !six_digits {
            return;
        }
        // A recovery code without its dash can start with six digits: wait a
        // moment to see whether more is typed.
        self.code_wait = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CODE_PAUSE).await;
            this.update_in(cx, |v, window, cx| {
                if v.code.value(cx) == typed {
                    v.submit_code(window, cx);
                }
            })
            .ok();
        }));
    }

    fn cancel_totp(&mut self, _: &CancelTotp, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_code_step(window, cx) {
            self.password.focus(window, cx);
            self.follow_route(window, cx);
        } else {
            self.cancel_sign_in(window, cx);
        }
    }

    /// Gives up on the sign-in under way: back to the form.
    pub fn cancel_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop_sign_in(window, cx) {
            if self.dialog.is_some() {
                self.refocus(window, cx);
            } else {
                self.password.focus(window, cx);
            }
            self.follow_route(window, cx);
        }
    }

    /// Ends the step that runs. Returns whether it could be ended.
    fn stop_sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Too late once the session starts: it opens in a moment.
        if !self.flow.can_cancel() || !self.backend.cancel(cx) {
            return false;
        }
        self.flow.cancel();
        self.step = None;
        // An answer still on its way finds another job and is dropped.
        self.job += 1;
        self.code.set_value("", window, cx);
        self.follow_step(cx);
        cx.notify();
        true
    }

    /// The user trusts the prompted certificate.
    pub fn trust_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A changed certificate needs its tick box first (TLS-5), whoever
        // calls this.
        let changed = matches!(self.flow.stage(), Stage::Certificate(p) if p.previous.is_some());
        let ticked = self.cert.as_ref().map(|c| c.read(cx).can_accept());
        if ticked == Some(false) || (changed && ticked.is_none()) {
            return;
        }
        let checking = match self.flow.stage() {
            Stage::Certificate(shown) if self.flow.job() == Job::Check => Some(shown.clone()),
            _ => None,
        };
        if let Some(fingerprint) = self.flow.trust() {
            self.cert = None;
            self.close_prompts(cx);
            let task = if let Some(shown) = checking {
                self.focus_form(window, cx);
                self.backend.trust_offered(&shown, cx)
            } else {
                self.refocus(window, cx);
                self.backend.trust_certificate(fingerprint, cx)
            };
            self.run(task, window, cx);
        }
    }

    /// The user refused the prompted certificate.
    pub fn reject_certificate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.flow.back_to_form() {
            self.cert = None;
            self.backend.abandon(cx);
            self.close_prompts(cx);
            self.refocus(window, cx);
            cx.notify();
        }
    }

    /// While a step runs its dialog stays open, as closing it would hide how
    /// a step that cannot be taken back ended, and the form keeps what was
    /// sent, as the answer is about that.
    fn follow_step(&self, cx: &mut Context<Self>) {
        let busy = self.flow.is_busy();
        let held = self.dialog.is_some() && busy;
        self.overlay.update(cx, |o, _| o.hold(held));
        for field in [&self.host, &self.username, &self.password, &self.code] {
            field.set_locked(busy, cx);
        }
    }

    fn run(&mut self, task: StepTask, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_step(cx);
        cx.notify();
        self.step = None;
        self.question.drop_it();
        self.opening = None;
        self.job += 1;
        let job = self.job;
        let models = self.models.clone();
        let backend = Rc::clone(&self.backend);
        let let_go = self.backend.letting_go();
        let handle = window.window_handle();
        // Detached: a sign-in under way goes on when the window closes to
        // the tray, and its session still gets its tab.
        cx.spawn(async move |this, cx| {
            let mut result = Some(task.await);
            let _ = handle.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if this.job == job
                        && let Some(result) = result.take()
                    {
                        this.finish(result, window, cx);
                    }
                })
            });
            match result {
                Some(Ok(BackendStep::Connected(info))) => {
                    cx.update(|cx| apply_signed_in(info, &models, &backend.saved_servers(), cx));
                }
                Some(_) if this.upgrade().is_none() => {
                    cx.update(let_go);
                }
                _ => {}
            }
        })
        .detach();
    }

    fn finish(
        &mut self,
        result: Result<BackendStep, StepFailure>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step = None;
        let next = self.flow.finish(result);
        // A code is used once: back on the form, the field starts empty.
        if !matches!(self.flow.stage(), Stage::Totp | Stage::Verifying) {
            self.code.set_value("", window, cx);
        }
        match next {
            Next::RetryConnect => {
                let task = self.backend.retry_connect(cx);
                self.run(task, window, cx);
            }
            Next::RetryAfter(wait) => self.retry_after(wait, window, cx),
            Next::Connected(info) => self.connected(info, window, cx),
            Next::Open(key) => {
                self.dialog = None;
                self.close_prompts(cx);
                self.password.clear_password(window, cx);
                self.opening = Some(key);
                self.show_opening(cx);
            }
            Next::GaveUp => {
                self.backend.abandon(cx);
                self.code.set_value("", window, cx);
                self.leave_dialog(window, cx);
            }
            Next::SignInInstead => self.leave_dialog(window, cx),
            Next::Registrations(found) => {
                if let Some(Dialog::Register(dialog)) = self.dialog.clone() {
                    let host = self.looked_up.clone();
                    // After this update: the dialog calls back into the screen.
                    window.defer(cx, move |window, cx| {
                        dialog.update(cx, |d, cx| d.looked_up(&host, found, window, cx));
                    });
                }
            }
            Next::PendingApproval => {
                if let Some(Dialog::Register(dialog)) = &self.dialog {
                    dialog.update(cx, |d, cx| d.received(window, cx));
                }
            }
            Next::Show => {
                if self.flow.stage() == &Stage::Form {
                    // A failed sign-in may have forgotten a saved password.
                    self.servers = self.backend.saved_servers();
                    self.check_untrusted(cx);
                    if self.shown && self.dialog.is_none() {
                        self.focus_wrong_field(window, cx);
                    }
                }
                self.show_stage(window, cx);
            }
        }
        self.follow_step(cx);
        self.follow_route(window, cx);
        cx.notify();
    }

    /// The account changed, or may have, without a session: on with the
    /// sign-in form, filled in with what the dialog sent.
    fn leave_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.is_some() {
            let (host, username) = std::mem::take(&mut self.sent);
            self.sign_in_instead(&host, &username, window, cx);
        }
    }

    /// Sends the password step again once a busy server may have room.
    fn retry_after(&mut self, wait: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let jitter = std::hash::RandomState::new().build_hasher().finish() % BUSY_JITTER_MS;
        let wait = wait + Duration::from_millis(jitter);
        self.step = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update_in(cx, |this, window, cx| {
                this.flow.retrying();
                let task = this.backend.retry_connect(cx);
                this.run(task, window, cx);
            })
            .ok();
        }));
    }

    fn show_stage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Behind a server's chat a question must not take the keyboard.
        if !self.shown {
            return;
        }
        match self.flow.stage().clone() {
            // Typing replaces a refused code.
            Stage::Totp => self.code.focus_all(window, cx),
            Stage::Certificate(prompt) => {
                let me = cx.entity().downgrade();
                let (yes, no) = (me.clone(), me.clone());
                let accept: OnChoice = Rc::new(move |window, cx| {
                    yes.update(cx, |v, cx| v.trust_certificate(window, cx)).ok();
                });
                let reject: OnChoice = Rc::new(move |window, cx| {
                    no.update(cx, |v, cx| v.reject_certificate(window, cx)).ok();
                });
                let card = cx.new(|cx| CertificateCard::new(prompt, accept, reject, window, cx));
                let on_dismiss = Box::new(move |window: &mut Window, cx: &mut App| {
                    me.update(cx, |v, cx| v.reject_certificate(window, cx)).ok();
                });
                self.overlay.update(cx, |o, cx| {
                    o.push(card.clone().into(), Some(on_dismiss), window, cx)
                });
                let safe = card.read(cx).safe_button();
                window.focus(&safe, cx);
                self.cert = Some(card);
            }
            _ => {}
        }
    }

    fn connected(&mut self, info: SignedInfo, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.close_prompts(cx);
        self.password.clear_password(window, cx);
        self.servers = self.backend.saved_servers();
        self.selected = Some(info.server.to_string());
        self.code.set_value("", window, cx);
        apply_signed_in(info, &self.models, &self.servers, cx);
    }

    fn field<F: IntoElement>(&self, label: Key, field: F, cx: &App) -> impl IntoElement + use<F> {
        let t = Theme::of(cx);
        div()
            .mb(t.space.s4)
            .child(
                div()
                    .mb(px(6.))
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(label).resolve().to_uppercase()),
            )
            .child(field)
    }

    fn code_field(&self, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .mb(t.space.s4)
            .child(
                div()
                    .mb(px(6.))
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::TotpLabel).resolve().to_uppercase()),
            )
            .child(
                div()
                    .font_family(MONO_FONT)
                    .child(self.code.render("totp".into())),
            )
            .child(
                div()
                    .debug_selector(|| "totp-hint".into())
                    .mt(px(6.))
                    .text_size(t.text.xs)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::TotpHint).resolve()),
            )
    }

    fn error_banner(&self, cx: &App) -> Option<AnyElement> {
        let mut lines = self.flow.error_lines();
        // An open dialog shows its own.
        if self.dialog.is_some() {
            lines.clear();
        }
        self.reveal.follow(&lines);
        if lines.is_empty() {
            return None;
        }
        let t = Theme::of(cx);
        Some(
            self.reveal
                .mark(div())
                .id("connect-error")
                .debug_selector(|| "connect-error".into())
                .mb(t.space.s4)
                .px(px(14.))
                .py(px(12.))
                .rounded(t.radius.sm)
                .bg(t.colors.red.opacity(0.12))
                .text_size(t.text.sm)
                .text_color(t.colors.text_danger)
                .flex()
                .flex_col()
                .gap(t.space.s1)
                .children(lines)
                .into_any_element(),
        )
    }

    fn notice_banners(&self, cx: &App) -> Vec<AnyElement> {
        let t = Theme::of(cx);
        self.notices
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let (key, path) = match n {
                    SavedFileNotice::PinsUnreadable(p) => (Key::SavedPinsUnreadable, p),
                    SavedFileNotice::FolderUnusable(p) => (Key::SavedFolderUnusable, p),
                    SavedFileNotice::ServersUnreadable(p) => (Key::SavedServersUnreadable, p),
                    SavedFileNotice::VoicePinsUnreadable(p) => (Key::SavedVoicePinsUnreadable, p),
                    SavedFileNotice::SettingsUnreadable(p) => (Key::SavedSettingsUnreadable, p),
                    SavedFileNotice::Newer(p) => (Key::SavedFileNewer, p),
                };
                let colour = if n.blocks_sign_in() {
                    t.colors.red
                } else {
                    t.colors.yellow
                };
                div()
                    .id(("saved-file-notice", i))
                    .mb(t.space.s4)
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(t.radius.sm)
                    .bg(colour.opacity(0.12))
                    .border_l_4()
                    .border_color(colour)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_normal)
                    .child(Text::new(key).arg("path", path.clone()).resolve())
                    .into_any_element()
            })
            .collect()
    }

    /// "Account deleted.", after the user deleted theirs.
    fn deleted_banner(&self, cx: &App) -> Option<AnyElement> {
        let t = Theme::of(cx);
        self.backend.account_deleted().then(|| {
            div()
                .debug_selector(|| "account-deleted".into())
                .mb(t.space.s4)
                .px(px(14.))
                .py(px(12.))
                .rounded(t.radius.sm)
                .bg(t.colors.green.opacity(0.12))
                .border_l_4()
                .border_color(t.colors.green)
                .text_size(t.text.sm)
                .text_color(t.colors.text_normal)
                .child(Text::new(Key::AccountDeleteDone).resolve())
                .into_any_element()
        })
    }

    fn logo(&self, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        div()
            .mb(px(28.))
            .flex()
            .flex_col()
            .items_center()
            .child(div().mb(t.space.s3).child(OcLogo::new(px(56.))))
            .child(
                div()
                    .text_size(t.text.display)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    // Product name, never translated.
                    .child(SharedString::new_static("OwnCord")),
            )
            .child(
                div()
                    .mt(t.space.s1)
                    .text_size(t.text.md)
                    .text_color(t.colors.text_muted)
                    .child(Text::new(Key::BrandTagline).resolve()),
            )
    }

    fn server_row(&self, server: &SavedServer, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let active = self.selected.as_deref() == Some(server.key.as_str());
        let name = server.shown_name().to_owned();
        // A server without a name goes by its address.
        let shown = UserText::new(name.clone()).0;
        let shown = if name == server.address {
            streamer::cover(shown, cx)
        } else {
            shown.into_any_element()
        };
        let (pick, ask) = (cx.entity().downgrade(), cx.entity().downgrade());
        let (auto, change) = (cx.entity().downgrade(), cx.entity().downgrade());
        let [k1, k2, k3, k4] = std::array::from_fn(|_| server.key.clone());
        let auto_on = server.auto_login;
        let id = SharedString::from(format!("server-{}", server.key));
        let launching = (self.models.read(cx).servers.read(cx)).is_launching(&server.key);
        let line = if launching {
            Some(Text::new(Key::Connecting).resolve())
        } else {
            self.health_line(&server.key)
        };
        let last = last_line(server, self.models.read(cx).tz());
        let last_key = server.key.clone();
        let key = server.key.clone();
        let (dot, line_color) = match self.health.get(&server.key).filter(|_| !launching) {
            Some(ServerHealth::Up { latency, .. }) if *latency < SLOW_ANSWER => {
                (Some(c.green), c.text_muted)
            }
            Some(
                ServerHealth::Up { .. }
                | ServerHealth::Degraded
                | ServerHealth::NeedsAppUpdate
                | ServerHealth::NeedsServerUpdate
                | ServerHealth::Untrusted,
            ) => (Some(c.yellow), c.text_warning),
            Some(ServerHealth::Unreachable) => (Some(c.red), c.text_danger),
            None => (None, c.text_muted),
        };
        owncord_ui::pressable(div().id(gpui::ElementId::Name(id.clone())), cx)
            .debug_selector({
                let id = id.clone();
                move || id.to_string()
            })
            .mx(t.space.s2)
            .px(t.space.s3)
            .py(t.space.s2)
            .rounded(t.radius.md)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(c.bg_active)
                } else {
                    d.hover(move |s| s.bg(c.bg_hover))
                }
            })
            .on_click(move |_, window, cx| {
                pick.update(cx, |v, cx| v.click_server(&k1, window, cx))
                    .ok();
            })
            .child(
                div()
                    .flex_none()
                    .relative()
                    .child(
                        ServerIcon::new(server.key.clone(), name.clone(), px(40.))
                            .radius(t.radius.md),
                    )
                    .when_some(dot, |d, dot| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-3.))
                                .bottom(px(-3.))
                                .size(px(12.))
                                .rounded_full()
                                .border_2()
                                .border_color(c.bg_secondary)
                                .bg(dot),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s2)
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(t.text.md)
                                    .text_color(c.header_primary)
                                    .child(shown),
                            )
                            .when(auto_on, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .debug_selector({
                                            let key = server.key.clone();
                                            move || format!("auto-login-{key}")
                                        })
                                        .px(t.space.s1)
                                        .rounded(t.radius.sm)
                                        .bg(c.bg_active)
                                        .text_size(t.text.xs)
                                        .text_color(c.text_muted)
                                        .child(Text::new(Key::ServersAutoLogin).resolve()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(streamer::cover(UserText::new(server.address.clone()).0, cx)),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("last-{last_key}"))
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(last),
                    )
                    .when_some(line, |d, line| {
                        d.child(
                            div()
                                .debug_selector(move || format!("health-{key}"))
                                .truncate()
                                .text_size(t.text.xs)
                                .text_color(line_color)
                                .child(line),
                        )
                    }),
            )
            .child(
                Button::icon(
                    gpui::ElementId::Name(SharedString::from(format!("{id}-menu"))),
                    IconName::EllipsisVertical,
                    Text::new(Key::ServersMenu),
                )
                .disabled(self.flow.is_busy())
                .with_menu(
                    server
                        .remembered
                        .is_some()
                        .then(|| {
                            let label = if auto_on {
                                Key::ServersAutoLoginOff
                            } else {
                                Key::ServersAutoLoginOn
                            };
                            MenuItem::new(Text::new(label), move |_, cx| {
                                auto.update(cx, |v, cx| v.set_server_auto_login(&k3, !auto_on, cx))
                                    .ok();
                            })
                        })
                        .into_iter()
                        .chain([
                            MenuItem::new(Text::new(Key::ServersEdit), move |window, cx| {
                                change
                                    .update(cx, |v, cx| v.open_edit_server(&k4, window, cx))
                                    .ok();
                            }),
                            MenuItem::new(Text::new(Key::ServersRemove), move |window, cx| {
                                ask.update(cx, |v, cx| v.ask_remove_server(&k2, window, cx))
                                    .ok();
                            })
                            .danger(),
                        ])
                        .collect(),
                ),
            )
            .into_any_element()
    }

    fn server_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let rows: Vec<AnyElement> = self
            .servers
            .iter()
            .map(|s| self.server_row(s, cx))
            .collect();
        let me = cx.entity().downgrade();
        let card = match &self.import_card {
            ImportCard::Hidden => None,
            ImportCard::Offer => {
                let (later, now) = (me.clone(), me.clone());
                Some(import_card::offer(
                    &self.import_offer,
                    self.flow.is_busy(),
                    move |_, cx| {
                        later.update(cx, |v, cx| v.decline_import(cx)).ok();
                    },
                    move |window, cx| {
                        now.update(cx, |v, cx| v.import_now(window, cx)).ok();
                    },
                    cx,
                ))
            }
            ImportCard::Done(done) => {
                let close = me.clone();
                let close = move |_: &mut Window, cx: &mut App| {
                    close.update(cx, |v, cx| v.close_import(cx)).ok();
                };
                Some(import_card::done(done, close, cx))
            }
        };
        let show_link = self.import_card == ImportCard::Hidden && !self.import_offer.is_empty();
        let empty = rows.is_empty() && card.is_none();
        let add = cx.entity().downgrade();
        div()
            .id("server-panel")
            .flex_none()
            .w(px(400.))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.colors.bg_secondary)
            .border_r_1()
            .border_color(t.colors.border)
            .children(self.way_back(cx).map(|(session, name)| {
                let navigator = self.models.read(cx).navigator.clone();
                div()
                    .debug_selector(|| "back-to-server".into())
                    .px(t.space.s4)
                    .pt(t.space.s4)
                    .child(
                        Button::new(
                            "back-to-server",
                            ButtonKind::Secondary,
                            Text::new(Key::BackToServer).arg("server", name),
                        )
                        .full_width()
                        .on_click(move |_, cx| {
                            navigator.update(cx, |n, cx| {
                                if n.open_server(session) {
                                    cx.notify();
                                }
                            });
                        }),
                    )
            }))
            .child(
                div()
                    .px(t.space.s5)
                    .pt(t.space.s5)
                    .pb(t.space.s2)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.text_faint)
                    .child(Text::new(Key::ServersHeading).resolve().to_uppercase()),
            )
            .child(
                div()
                    .id("server-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(card)
                    .children(rows)
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(t.space.s5)
                                .py(t.space.s2)
                                .text_size(t.text.sm)
                                .text_color(t.colors.text_muted)
                                .child(Text::new(Key::ServersEmpty).resolve()),
                        )
                    }),
            )
            .child(
                div()
                    .p(t.space.s4)
                    .child(
                        Button::new(
                            "add-server",
                            ButtonKind::Secondary,
                            Text::new(Key::ServersAdd),
                        )
                        .full_width()
                        .disabled(self.flow.is_busy())
                        .on_click(move |window, cx| {
                            add.update(cx, |v, cx| v.open_add_server(window, cx)).ok();
                        }),
                    )
                    .when(show_link && !self.flow.is_busy(), |d| {
                        let open = move |_: &mut Window, cx: &mut App| {
                            me.update(cx, |v, cx| v.open_import(cx)).ok();
                        };
                        d.child(import_card::link(open, cx))
                    }),
            )
    }

    fn sign_in_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = match self.flow.stage() {
            _ if self.flow.is_retrying() => Key::ServerBusyRetrying,
            Stage::SigningIn | Stage::Trusting => Key::SigningIn,
            Stage::SigningOut => Key::SigningOut,
            _ => Key::SignInTitle,
        };
        let busy = self.flow.is_busy();
        div()
            .id("sign-in-form")
            .child(self.logo(cx))
            .children(self.notice_banners(cx))
            .children(self.deleted_banner(cx))
            .children(self.error_banner(cx))
            .child(self.field(Key::HostLabel, self.host.render("host".into()), cx))
            .child(self.field(
                Key::UsernameLabel,
                self.username.render("username".into()),
                cx,
            ))
            .child(self.field(
                Key::PasswordLabel,
                self.password.render_password("password".into()),
                cx,
            ))
            .child(self.login_choices_row(busy, cx))
            .child(
                Button::new("sign-in", ButtonKind::Primary, Text::new(label))
                    .large()
                    .full_width()
                    .loading(busy)
                    .disabled(self.sign_in_blocked())
                    .on_click({
                        let me = cx.entity().downgrade();
                        move |window, cx| {
                            me.update(cx, |v, cx| v.submit(window, cx)).ok();
                        }
                    }),
            )
            .child(self.account_links(cx))
            .into_any_element()
    }

    /// The app's settings, before any sign-in too (UI-154).
    fn settings_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let space = Theme::of(cx).space.s3;
        let navigator = self.models.read(cx).navigator.clone();
        div()
            .debug_selector(|| "connect-settings".into())
            .absolute()
            .top(space)
            .right(space)
            .child(
                Button::icon(
                    "connect-settings",
                    IconName::Settings,
                    Text::new(Key::Settings),
                )
                .on_click(move |_, cx| {
                    navigator.update(cx, |n, cx| {
                        if n.reopen_settings() {
                            cx.notify();
                        }
                    });
                }),
            )
    }

    /// The ways in without a password: register and recover. While a sign-in
    /// runs Cancel takes their place, so nothing on the form moves.
    fn account_links(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let off = self.flow.is_busy() || self.sign_in_blocked();
        let link = |id: &'static str, key: Key| {
            let el = div().id(id);
            let el = if off {
                el
            } else {
                owncord_ui::pressable(el, cx)
            };
            el.debug_selector(move || id.into())
                .text_size(t.text.sm)
                .text_color(t.colors.text_link)
                .underline()
                .when(!off, |d| d.cursor_pointer())
                .child(Text::new(key).resolve())
        };
        let cancel = self.flow.can_cancel().then(|| {
            let me = cx.entity().downgrade();
            div()
                .debug_selector(|| "sign-in-cancel".into())
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .child(
                    Button::new("sign-in-cancel", ButtonKind::Ghost, Text::new(Key::Cancel))
                        .full_width()
                        .on_click(move |window, cx| {
                            me.update(cx, |v, cx| v.cancel_sign_in(window, cx)).ok();
                        }),
                )
        });
        let links = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(t.space.s2)
            .when(off, |d| d.opacity(0.5))
            .when(cancel.is_some(), |d| d.invisible())
            .child(
                link("register-link", Key::RegisterLink)
                    .on_click(cx.listener(|v, _, window, cx| v.open_register(window, cx))),
            )
            .child(
                link("recover-link", Key::RecoverLink)
                    .on_click(cx.listener(|v, _, window, cx| v.open_recover(window, cx))),
            );
        div()
            .relative()
            .mt(t.space.s4)
            .child(links)
            .children(cancel)
    }

    fn login_choices_row(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let (me1, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        let saved = self.uses_saved_password(cx);
        div()
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .mb(t.space.s4)
            .when(saved, |d| {
                d.child(
                    div()
                        .debug_selector(|| "password-saved".into())
                        .text_size(t.text.xs)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(Key::PasswordSaved).resolve()),
                )
            })
            .child(
                div()
                    .flex()
                    .gap(t.space.s4)
                    .when(busy, |d| d.opacity(0.5))
                    .child(
                        CheckBox::new("remember-password", Text::new(Key::RememberPassword))
                            .checked(self.remember)
                            .on_change(move |on, _, cx| {
                                if let Some(v) = me1.upgrade() {
                                    v.update(cx, |v, cx| {
                                        if !v.flow.is_busy() {
                                            v.set_remember(on, cx);
                                        }
                                    });
                                }
                            }),
                    )
                    .child(
                        CheckBox::new("auto-connect", Text::new(Key::AutoConnect))
                            .checked(self.auto_login)
                            .on_change(move |on, _, cx| {
                                if let Some(v) = me2.upgrade() {
                                    v.update(cx, |v, cx| {
                                        if !v.flow.is_busy() {
                                            v.set_auto_login(on, cx);
                                        }
                                    });
                                }
                            }),
                    ),
            )
            .children(self.remember.then(|| self.store_note(cx)).flatten())
    }

    /// Under the tick boxes while something is to be remembered and there
    /// is no keychain: the question what to do, or where it is kept.
    fn store_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Theme::of(cx);
        let c = t.colors;
        match self.store? {
            SecretStore::Keychain => return None,
            SecretStore::Files => {
                return Some(
                    div()
                        .debug_selector(|| "store-in-file".into())
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(Key::StoredInFile).resolve())
                        .into_any_element(),
                );
            }
            SecretStore::Nowhere => {}
        }
        let (forget, keep) = (cx.entity().downgrade(), cx.entity().downgrade());
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::NoStoreTitle).resolve()),
            )
            .child(Text::new(Key::NoStoreHint).resolve())
            .child(
                div()
                    .mt(t.space.s2)
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(|| "no-store-forget".into()).child(
                            Button::new(
                                "no-store-forget",
                                ButtonKind::Secondary,
                                Text::new(Key::NoStoreForget),
                            )
                            .on_click(move |_, cx| {
                                forget.update(cx, |v, cx| v.set_remember(false, cx)).ok();
                            }),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "no-store-file".into()).child(
                            Button::new(
                                "no-store-file",
                                ButtonKind::Primary,
                                Text::new(Key::NoStoreFile),
                            )
                            .loading(self.store_asked.is_some())
                            .on_click(move |_, cx| {
                                keep.update(cx, |v, cx| v.keep_in_files(cx)).ok();
                            }),
                        ),
                    ),
            );
        Some(
            div()
                .debug_selector(|| "no-store".into())
                .p(t.space.s3)
                .flex()
                .gap(t.space.s3)
                .rounded(t.radius.md)
                .border_1()
                .border_color(c.yellow)
                .bg(c.yellow.opacity(0.1))
                .child(icon(IconName::KeyRound).size(px(20.)).text_color(c.yellow))
                .child(text)
                .into_any_element(),
        )
    }

    fn totp_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::of(cx);
        let busy = self.flow.stage() == &Stage::Verifying;
        let label = if busy {
            Key::TotpVerifying
        } else {
            Key::TotpVerify
        };
        let me = cx.entity().downgrade();
        let me2 = me.clone();
        div()
            .id("totp-form")
            .child(
                div()
                    .mx_auto()
                    .mb(px(20.))
                    .size(px(48.))
                    .rounded(t.radius.lg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(t.colors.accent.opacity(0.14))
                    .text_color(t.colors.accent)
                    .child(icon(IconName::ShieldCheck).size(px(24.))),
            )
            .child(
                div()
                    .flex()
                    .justify_center()
                    .mb(px(6.))
                    .text_size(t.text.xxl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(Key::TotpTitle).resolve()),
            )
            .child(
                div()
                    .mb(t.space.s6)
                    .text_size(t.text.md)
                    .text_color(t.colors.text_muted)
                    .text_center()
                    .child(
                        Text::new(Key::TotpDescription)
                            .arg("server", self.code_server(cx))
                            .resolve(),
                    ),
            )
            .children(self.error_banner(cx))
            .child(self.code_field(cx))
            .child(
                Button::new("totp-verify", ButtonKind::Primary, Text::new(label))
                    .large()
                    .full_width()
                    .loading(busy)
                    .on_click(move |window, cx| {
                        me.update(cx, |v, cx| v.submit_code(window, cx)).ok();
                    }),
            )
            .child(
                div().mt(t.space.s2).child(
                    Button::new("totp-cancel", ButtonKind::Ghost, Text::new(Key::TotpBack))
                        .full_width()
                        .on_click(move |window, cx| {
                            me2.update(cx, |v, cx| v.cancel_totp(&CancelTotp, window, cx))
                                .ok();
                        }),
                ),
            )
            .into_any_element()
    }
}

/// Where a server opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) session: SessionId,
    /// The channel the last session there showed.
    pub(crate) channel: Option<ChannelId>,
}

impl Place {
    /// Shows it in the main pane.
    pub(crate) fn open(self, models: &Entity<ViewModels>, cx: &mut App) {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            let opened = match self.channel {
                Some(channel) => n.open_channel(self.session, channel),
                None => n.open_server(self.session),
            };
            if opened {
                cx.notify();
            }
        });
    }
}

/// Puts a finished sign-in into the app: its drafts, its tab and, when the
/// sign-in screen is still shown, its place. Needs no window.
fn apply_signed_in(
    info: SignedInfo,
    models: &Entity<ViewModels>,
    saved: &[SavedServer],
    cx: &mut App,
) {
    let place = put_in_tab(info, models, saved, None, cx);
    let n = models.read(cx).navigator.read(cx);
    // The user went elsewhere, or asked for something else here meanwhile:
    // the new server waits in its tab.
    if n.main() == Route::Connect && !n.is_wanted_on_connect() {
        place.open(models, cx);
    }
}

/// Gives a finished sign-in its tab, with its drafts and what the user should
/// know. One of a launch, whose servers are `launched`, leaves the active tab
/// as it is.
pub(crate) fn put_in_tab(
    info: SignedInfo,
    models: &Entity<ViewModels>,
    saved: &[SavedServer],
    launched: Option<&[Arc<str>]>,
    cx: &mut App,
) -> Place {
    let m = models.read(cx);
    let (servers, drafts) = (m.servers.clone(), m.drafts.clone());
    // Before the navigator opens a channel, whose composer takes its
    // draft back.
    drafts.update(cx, |d, _| {
        for (channel, draft) in info.drafts {
            let key = DraftKey {
                session: info.session,
                channel,
            };
            d.set(key, draft.into());
        }
    });
    // The last channel is in the warm start the session showed first;
    // once the tree holds this session and the channel is gone (a
    // `ready` already removed it), the server opens instead.
    let tree = models.read(cx).tree_of(info.session, cx);
    let channel = info
        .last_channel
        .filter(|c| tree.is_none_or(|t| t.session().is_none() || t.channel(*c).is_some()));
    let name = saved
        .iter()
        .find(|s| s.key == *info.server)
        .map_or(&*info.server, SavedServer::shown_name);
    servers.update(cx, |s, cx| {
        match launched {
            Some(all) => s.signed_in_behind(&info.server, name, info.session, all),
            None => {
                s.signed_in(&info.server, name, info.session);
            }
        }
        if let Some(name) = &info.user_name {
            s.set_user_name(info.session, name);
        }
        if let Some(user) = info.user {
            s.set_user(info.session, user);
        }
        if info.waiting {
            s.wait_for(info.session);
        }
        cx.notify();
    });
    models.update(cx, |m, cx| m.signed_in(info.session, cx));
    // After the switch: leaving a server clears the messages about it.
    let (notes, name) = (info.notes, name.to_owned());
    cx.defer(move |cx| {
        for note in notes {
            note.toast(&name).show(cx);
        }
    });
    Place {
        session: info.session,
        channel,
    }
}

/// Who signed in last on a saved server and when: "alder · 22 Dec, 18:02".
fn last_line(server: &SavedServer, tz: &TimeZone) -> SharedString {
    let when = server
        .last_connected
        .and_then(|at| local_time(at, tz))
        .map_or_else(
            || Text::new(Key::ServerNever).resolve(),
            |t| t.strftime("%-d %b, %H:%M").to_string().into(),
        );
    if server.username.is_empty() {
        return when;
    }
    Text::new(Key::ServerLastUser)
        .arg("user", UserText::new(server.username.clone()).0)
        .arg("when", when)
        .resolve()
}

impl Render for ConnectView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let (bg, fg, bar_bg, bar_h, form_w) = (
            t.colors.bg_primary,
            t.colors.text_normal,
            t.colors.bg_tertiary,
            t.layout.top_bar_height,
            t.layout.form_width,
        );
        let content = match self.flow.stage() {
            Stage::Totp | Stage::Verifying => self.totp_form(cx),
            _ => self.sign_in_form(cx),
        };
        div()
            .id("connect-screen")
            .key_context(CONNECT_CONTEXT)
            .on_action(cx.listener(Self::cancel_totp))
            .capture_key_down(cx.listener(|this, _, _, cx| this.in_use(cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .child(
                TopBar::new()
                    .h(bar_h)
                    .bg(bar_bg)
                    .child(div().flex_1())
                    .children(owncord_ui::chrome::in_top_bar(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.server_panel(cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(
                                div()
                                    .id("connect-panel")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(self.reveal.scroll())
                                    // As high as the panel or as its content:
                                    // the top stays in reach either way.
                                    .child(
                                        div()
                                            .min_h_full()
                                            .p(px(40.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(div().w_full().max_w(form_w).child(content)),
                                    ),
                            )
                            .child(self.settings_button(cx)),
                    ),
            )
            .when(self.overlay.read(cx).depth() > 0, |d| {
                d.child(self.overlay.clone())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_who_signed_in_last_and_when() {
        let profiles = owncord_client::ProfileStore::new(None);
        let key = profiles.add("Friends", "chat.example").unwrap();
        let line = || last_line(&profiles.list()[0], &TimeZone::UTC).to_string();
        assert_eq!(line(), "Never");
        // 2026-12-22 18:02 UTC.
        let at = 1_797_962_520;
        profiles
            .remember(&key, "chat.example", "alder", None, at)
            .unwrap();
        assert_eq!(line(), "alder \u{b7} 22 Dec, 18:02");
    }
}
