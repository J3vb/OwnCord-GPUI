//! Account > Security (UI-41): username, two-factor, recovery kit,
//! password, signed-in devices, API tokens and deleting the account, as
//! the current client's Account tab (J3vb/OwnCord
//! `Client/src/features/settings/AccountTab.ts` and the files it uses).
//!
//! One form is open at a time, under its row. A secret shown once, and a
//! request that will answer with one, hold the page: other rows stay off
//! and leaving asks first ([`AccountPage::hold`]). Where nobody can be
//! asked (the window closes, the server changes, the session ends), the
//! secret goes to [`KeptSecret`](crate::KeptSecret).

mod add_phone;
mod view;

use std::cell::Cell;
use std::collections::HashSet;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, ClipboardItem, Context, Entity, FocusHandle, ScrollHandle, SharedString, Subscription,
    Window,
};
use owncord_client::account::{
    AccountApi, AccountError, AccountResult, ApiToken, Changed, MIN_PASSWORD_CHARS,
    RecoveryKitStatus, SignedInDevice, TotpSetup,
};
use owncord_client::types::{ExposeSecret as _, SecretString, SessionId};
use owncord_client::username_input::{UsernameError, check_new_username};
use owncord_ui::qr::QrCode;
use owncord_ui::{FieldEvent, Key, Text, TextField, UserText};
use owncord_viewmodel::ViewModels;

use self::add_phone::{AddPhoneApi, AddPhoneForm};
use crate::kept_secret::{SecretKind, expect, keep, on_page};
use crate::pages::Setting;
use crate::privacy::Load;
use crate::{SettingsActions, ask};

/// How long "Copied" shows on a copy button.
const COPIED: Duration = Duration::from_millis(1500);
/// How long a success line shows.
const DONE: Duration = Duration::from_secs(3);

/// The page's search labels.
pub const SEARCH_LABELS: &[Setting] = &[
    Setting::new("", Key::ProfileHeading),
    Setting::new("", Key::ProfileDisplayName),
    Setting::new("", Key::ProfileAbout),
    Setting::new("", Key::UploadsAvatar),
    Setting::new("", Key::PictureBanner),
    Setting::new("", Key::ProfileBannerColour),
    Setting::new("", Key::UsernameLabel),
    Setting::new("", Key::AccountTwoFactorTitle),
    Setting::new("", Key::AccountCodesNew),
    Setting::new("", Key::AccountKitTitle),
    Setting::new("", Key::AccountPasswordTitle),
    Setting::new("", Key::AccountSignedInTitle),
    Setting::new("", Key::AccountSignedInAll),
    Setting::new("", Key::AccountTokensTitle),
    Setting::new("", Key::AddPhone),
    Setting::new("", Key::StatusShowMeAs),
    Setting::new("", Key::AccountDeleteTitle),
];

/// The page's rows, each with one button that opens a form under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The username.
    Name,
    /// Two-factor authentication.
    TwoFactor,
    /// The recovery kit.
    Kit,
    /// The password.
    Password,
    /// Signed-in devices and API tokens.
    Devices,
    /// Signing a phone in.
    Phone,
    /// Deleting the account.
    Delete,
}

const ROWS: usize = 7;

/// A two-factor setup waiting for its first code.
struct Setup {
    /// The password that started it: the confirm asks for it again.
    password: SecretString,
    uri: SecretString,
    key: Option<SecretString>,
    qr: Option<QrCode>,
    codes: SecretString,
    /// The confirm got no answer: two-factor may be on, and these codes
    /// are the only way back in without the app.
    unconfirmed: bool,
}

/// The open form.
enum Form {
    Name,
    /// The password that starts a two-factor setup.
    TotpStart,
    TotpSetup(Box<Setup>),
    /// Two-factor is on: turn it off or make new recovery codes.
    TotpManage,
    TotpOff,
    NewCodes,
    /// New recovery codes, shown once.
    Codes(SecretString),
    KitStart,
    /// The kit's secret, shown once.
    KitSecret(SecretString),
    Password,
    /// The devices list; `end_all` asks before signing all of them out.
    Devices {
        end_all: bool,
    },
    AddPhone(Entity<AddPhoneForm>),
    Delete,
}

impl Form {
    fn row(&self) -> Row {
        match self {
            Self::Name => Row::Name,
            Self::TotpStart
            | Self::TotpSetup(_)
            | Self::TotpManage
            | Self::TotpOff
            | Self::NewCodes
            | Self::Codes(_) => Row::TwoFactor,
            Self::KitStart | Self::KitSecret(_) => Row::Kit,
            Self::Password => Row::Password,
            Self::Devices { .. } => Row::Devices,
            Self::AddPhone(_) => Row::Phone,
            Self::Delete => Row::Delete,
        }
    }
}

/// What stands in the way of leaving the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// Nothing.
    Free,
    /// A request is out whose secret is lost by leaving: stay until it
    /// is answered.
    Waiting,
    /// A secret is on screen that cannot be shown again: ask first.
    Secret,
    /// The code of a two-factor setup is on screen, and may be in the
    /// user's app already: ask first.
    Setup,
}

/// What the page asks for when it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    TwoFactor,
    Kit,
    Devices,
    Tokens,
}

/// The two texts that can be copied apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
    Key,
    Codes,
}

/// The security part of the Account tab.
pub struct AccountPage {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    session: Option<SessionId>,
    /// Counts visits: an answer to an earlier one is dropped.
    visit: u64,
    api: Option<Arc<dyn AccountApi>>,
    /// Set when the server can sign a phone in.
    phones: Option<Arc<dyn AddPhoneApi>>,
    two_factor: Load<bool>,
    kit: Load<RecoveryKitStatus>,
    devices: Load<Vec<SignedInDevice>>,
    /// Which devices listing is the newest.
    listing: u64,
    tokens: Load<Vec<ApiToken>>,
    form: Option<Form>,
    /// A form's request is out.
    busy: bool,
    /// That request answers with a secret.
    awaits_secret: bool,
    /// Whose secret is on screen, known when it arrived.
    secret_of: SharedString,
    /// What is wrong with the open form.
    problem: Option<Key>,
    /// The line under a row after its form did its work.
    done: Option<(Row, Key)>,
    done_count: u64,
    /// The accounts whose change went through while their other devices
    /// are still signed in.
    others_stay: HashSet<SessionId>,
    password: TextField,
    new_password: TextField,
    confirm: TextField,
    code: TextField,
    name: TextField,
    revoke_tokens: bool,
    show_link: bool,
    copied: Option<Copy>,
    copied_count: u64,
    row_focus: [FocusHandle; ROWS],
    /// The settings page's scroll, and the row to bring into view once it
    /// is laid out.
    scroll: ScrollHandle,
    reveal: Rc<Cell<Option<Row>>>,
    _subscriptions: Vec<Subscription>,
}

impl AccountPage {
    /// The page over `models`, calling the server through `actions`, drawn
    /// in the page that `scroll` scrolls.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        scroll: ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut field = |hint, masked| TextField::new(Text::new(hint), masked, window, cx);
        let password = field(Key::AccountSecurityOwnPassword, true);
        let new_password = field(Key::AccountPasswordNew, true);
        let confirm = field(Key::AccountPasswordConfirm, true);
        let code = field(Key::AccountTwoFactorCode, false);
        let name = field(Key::AccountNameNew, false);
        let mut _subscriptions: Vec<Subscription> =
            [&password, &new_password, &confirm, &code, &name]
                .map(|f| {
                    let field = f.clone();
                    f.subscribe(window, cx, move |this: &mut Self, event, window, cx| {
                        match event {
                            FieldEvent::Submit => this.submit(window, cx),
                            // Clearing a field after a refusal keeps the reason.
                            FieldEvent::Changed if !field.value(cx).is_empty() => {
                                this.problem = None;
                            }
                            FieldEvent::Changed => {}
                        }
                        cx.notify();
                    })
                })
                .into();
        // The page goes with its window.
        _subscriptions.push(cx.on_release(Self::keep_secret));
        Self {
            models,
            actions,
            session: None,
            visit: 0,
            api: None,
            phones: None,
            two_factor: Load::Idle,
            kit: Load::Idle,
            devices: Load::Idle,
            listing: 0,
            tokens: Load::Idle,
            form: None,
            busy: false,
            awaits_secret: false,
            secret_of: SharedString::default(),
            problem: None,
            done: None,
            done_count: 0,
            others_stay: HashSet::new(),
            password,
            new_password,
            confirm,
            code,
            name,
            revoke_tokens: true,
            show_link: false,
            copied: None,
            copied_count: 0,
            row_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            scroll,
            reveal: Rc::default(),
            _subscriptions,
        }
    }

    /// The page shows for `session` now, or not at all: a change starts
    /// afresh and forgets everything typed and shown.
    pub fn show(
        &mut self,
        session: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session == session {
            return;
        }
        self.keep_secret(cx);
        self.leave_devices(cx);
        self.session = session;
        self.visit += 1;
        self.api = session.and_then(|s| self.actions.account(s, cx));
        self.form = None;
        self.busy = false;
        self.awaits_secret = false;
        self.done = None;
        self.reset_fields(window, cx);
        self.two_factor = Load::Idle;
        self.kit = Load::Idle;
        self.devices = Load::Idle;
        self.tokens = Load::Idle;
        for part in [Part::TwoFactor, Part::Kit, Part::Devices, Part::Tokens] {
            self.load(part, window, cx);
        }
        self.find_phones(window, cx);
        cx.notify();
    }

    /// Whether the page can be left.
    #[must_use]
    pub fn hold(&self) -> Hold {
        match &self.form {
            _ if self.awaits_secret => Hold::Waiting,
            // The recovery codes are on screen while the server turns
            // two-factor on.
            Some(Form::TotpSetup(_)) if self.busy => Hold::Waiting,
            Some(Form::TotpSetup(setup)) if setup.unconfirmed => Hold::Secret,
            Some(Form::TotpSetup(_)) => Hold::Setup,
            Some(Form::Codes(_) | Form::KitSecret(_)) => Hold::Secret,
            _ => Hold::Free,
        }
    }

    /// Whose account this is: "owl · My server".
    fn whose(&self, cx: &App) -> SharedString {
        let servers = self.models.read(cx).servers.read(cx);
        let entry =
            (servers.entries().iter()).find(|e| e.session.is_some() && e.session == self.session);
        entry
            .map(|e| match self.models.read(cx).own_name(e, cx) {
                Some(user) => format!(
                    "{} · {}",
                    UserText::new(&*user).0,
                    UserText::new(&*e.name).0
                ),
                None => UserText::new(&*e.name).0.to_string(),
            })
            .unwrap_or_default()
            .into()
    }

    /// A secret nobody could be asked about outlives the page.
    fn keep_secret(&mut self, cx: &mut App) {
        let (kind, text) = match self.form.take() {
            Some(Form::Codes(text)) => (SecretKind::Codes, text),
            Some(Form::KitSecret(text)) => (SecretKind::Kit, text),
            Some(Form::TotpSetup(setup)) if setup.unconfirmed => (SecretKind::Codes, setup.codes),
            other => {
                self.form = other;
                return;
            }
        };
        keep(kind, self.secret_of.clone(), text, cx);
    }

    /// The devices list goes out of sight: what was new in it is reviewed.
    fn leave_devices(&mut self, cx: &mut App) {
        let seen = matches!(self.devices, Load::Ready(_));
        if let (Some(Form::Devices { .. }), Some(session), true) = (&self.form, self.session, seen)
        {
            crate::sign_in_notice::reviewed(session, cx);
        }
    }

    fn new_devices(&self, cx: &App) -> Vec<i64> {
        (self.session)
            .map(|s| crate::sign_in_notice::new_devices(s, cx))
            .unwrap_or_default()
    }

    /// The user leaves a secret behind.
    pub fn drop_secret(&mut self, cx: &mut Context<Self>) {
        if matches!(self.hold(), Hold::Secret | Hold::Setup) {
            self.form = None;
            cx.notify();
        }
    }

    /// Opens the devices list, asked afresh (the sign-in notice's button).
    pub fn review_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.form, Some(Form::Devices { .. })) {
            self.open(Form::Devices { end_all: false }, window, cx);
        }
        self.reveal.set(Some(Row::Devices));
        if self.devices != Load::Loading {
            self.load(Part::Devices, window, cx);
        }
    }

    /// Recommended steps that are open: two-factor off, no recovery kit;
    /// `None` until both are known.
    #[must_use]
    pub fn steps(&self) -> Option<usize> {
        let two_factor = match &self.two_factor {
            Load::Ready(on) => !on,
            Load::Unavailable => false,
            _ => return None,
        };
        let kit = match &self.kit {
            Load::Ready(kit) => !kit.enrolled,
            Load::Unavailable => false,
            _ => return None,
        };
        Some(usize::from(two_factor) + usize::from(kit))
    }

    /// A request is out or a secret shows: only that form takes input.
    pub(crate) fn locked(&self) -> bool {
        self.busy || self.hold() != Hold::Free
    }

    /// Whether `row`'s button waits for the open form. A started two-factor
    /// setup can still be cancelled by its own.
    pub(crate) fn row_waits(&self, row: Row) -> bool {
        self.locked() && !(self.hold() == Hold::Setup && self.open_row() == Some(row))
    }

    fn open_row(&self) -> Option<Row> {
        self.form.as_ref().map(Form::row)
    }

    /// Runs `work` against the server, then `then` with its answer, even
    /// when the page has moved on meanwhile (its `bool`: still the same
    /// visit).
    fn call<T: Send + 'static, F>(
        &mut self,
        work: impl FnOnce(Arc<dyn AccountApi>) -> F,
        then: impl FnOnce(&mut Self, AccountResult<T>, bool, &mut Window, &mut Context<Self>) + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = AccountResult<T>> + Send + 'static,
    {
        let Some(api) = &self.api else { return };
        let work = work(Arc::clone(api));
        let task = ask(&*self.actions, work, cx);
        let visit = self.visit;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task.await;
            this.update_in(cx, |this, window, cx| {
                let current = this.visit == visit;
                then(this, answer, current, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Asks the server for one part of the page.
    fn load(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        fn loaded<T>(answer: AccountResult<T>) -> Load<T> {
            match answer {
                Ok(v) => Load::Ready(v),
                Err(AccountError::NotFound) => Load::Unavailable,
                Err(_) => Load::Failed,
            }
        }
        if self.api.is_none() {
            return;
        }
        match part {
            Part::TwoFactor => {
                self.two_factor = Load::Loading;
                self.call(
                    |api| async move { api.totp_enabled().await },
                    |this, answer, current, _, _| {
                        if current {
                            this.two_factor = loaded(answer);
                        }
                    },
                    window,
                    cx,
                );
            }
            Part::Kit => {
                self.kit = Load::Loading;
                self.call(
                    |api| async move { api.recovery_kit().await },
                    |this, answer, current, _, _| {
                        if current {
                            this.kit = loaded(answer);
                        }
                    },
                    window,
                    cx,
                );
            }
            Part::Devices => {
                self.devices = Load::Loading;
                self.listing += 1;
                let listing = self.listing;
                let session = self.session;
                self.call(
                    |api| async move { api.devices().await },
                    move |this, answer, current, _, cx| {
                        // This answer may be the only one with the marks.
                        if let (Some(session), Ok(devices)) = (session, &answer) {
                            let in_sight =
                                current && matches!(this.form, Some(Form::Devices { .. }));
                            crate::sign_in_notice::listed(session, devices, in_sight, cx);
                        }
                        if current && this.listing == listing {
                            this.devices = loaded(answer);
                        }
                    },
                    window,
                    cx,
                );
            }
            Part::Tokens => {
                self.tokens = Load::Loading;
                self.call(
                    |api| async move { api.api_tokens().await },
                    |this, answer, current, _, _| {
                        if current {
                            this.tokens = loaded(answer);
                        }
                    },
                    window,
                    cx,
                );
            }
        }
    }

    fn reset_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = [
            &self.password,
            &self.new_password,
            &self.confirm,
            &self.code,
            &self.name,
        ];
        for field in fields {
            field.set_value("", window, cx);
        }
        self.problem = None;
        self.revoke_tokens = true;
        self.show_link = false;
        self.copied = None;
    }

    /// Opens `form` in place of the open one, its first field focused.
    fn open(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_fields(window, cx);
        self.done = None;
        if form.row() != Row::Devices {
            self.leave_devices(cx);
        }
        match &form {
            Form::Name => {
                let name = self.own_name(cx);
                self.name.set_value(name, window, cx);
                self.name.focus(window, cx);
            }
            Form::TotpSetup(_) => self.code.focus(window, cx),
            Form::AddPhone(form) => form.read(cx).password_field().focus(window, cx),
            Form::TotpStart
            | Form::TotpOff
            | Form::NewCodes
            | Form::KitStart
            | Form::Password
            | Form::Delete => self.password.focus(window, cx),
            Form::TotpManage | Form::Codes(_) | Form::KitSecret(_) | Form::Devices { .. } => {
                let row = form.row();
                window.focus(self.row_handle(row), cx);
            }
        }
        self.reveal.set(Some(form.row()));
        self.form = Some(form);
        cx.notify();
    }

    /// Closes the open form and forgets what it held; the focus goes to
    /// its row's button.
    fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_devices(cx);
        if let Some(form) = self.form.take() {
            window.focus(self.row_handle(form.row()), cx);
        }
        self.reset_fields(window, cx);
        cx.notify();
    }

    fn row_handle(&self, row: Row) -> &FocusHandle {
        let [name, two_factor, kit, password, devices, phone, delete] = &self.row_focus;
        match row {
            Row::Name => name,
            Row::TwoFactor => two_factor,
            Row::Kit => kit,
            Row::Password => password,
            Row::Devices => devices,
            Row::Phone => phone,
            Row::Delete => delete,
        }
    }

    /// The button of `row`: opens its form, or closes it.
    pub fn press(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        if self.row_waits(row) {
            return;
        }
        if self.open_row() == Some(row) {
            self.close_form(window, cx);
            return;
        }
        let form = match row {
            Row::Name => Form::Name,
            Row::TwoFactor => match self.two_factor {
                Load::Ready(true) => Form::TotpManage,
                Load::Ready(false) => Form::TotpStart,
                _ => return self.load(Part::TwoFactor, window, cx),
            },
            Row::Kit => match self.kit {
                Load::Ready(_) => Form::KitStart,
                _ => return self.load(Part::Kit, window, cx),
            },
            Row::Password => Form::Password,
            Row::Devices => Form::Devices { end_all: false },
            Row::Phone => return self.open_add_phone(window, cx),
            Row::Delete => Form::Delete,
        };
        self.open(form, window, cx);
    }

    /// Leaves a form's second step ("Cancel"): two-factor goes back to its
    /// choices, the rest closes.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        match self.form {
            Some(Form::TotpOff | Form::NewCodes) => self.open(Form::TotpManage, window, cx),
            Some(Form::Devices { end_all: true }) => {
                self.form = Some(Form::Devices { end_all: false });
                self.problem = None;
                window.focus(self.row_handle(Row::Devices), cx);
                cx.notify();
            }
            _ => self.close_form(window, cx),
        }
    }

    fn refuse(&mut self, why: Key, cx: &mut Context<Self>) {
        self.problem = Some(why);
        self.reveal.set(self.open_row());
        cx.notify();
    }

    /// The typed password, taken out of its field; `None` when there is
    /// none.
    fn take_password(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SecretString> {
        let typed = self.password.value(cx);
        if typed.is_empty() {
            self.refuse(Key::AccountSecurityPasswordNeeded, cx);
            return None;
        }
        self.password.set_value("", window, cx);
        Some(SecretString::from(typed.to_string()))
    }

    /// Sends the open form (its button, or Enter in a field).
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.problem = None;
        cx.notify();
        match &self.form {
            Some(Form::Name) => self.submit_name(window, cx),
            Some(Form::TotpStart) => self.start_two_factor(window, cx),
            Some(Form::TotpSetup(setup)) => {
                let password = setup.password.clone();
                self.confirm_two_factor(password, window, cx);
            }
            Some(Form::TotpOff) => self.end_two_factor(window, cx),
            Some(Form::NewCodes) => self.new_codes(window, cx),
            Some(Form::KitStart) => self.new_kit(window, cx),
            Some(Form::Password) => self.change_password(window, cx),
            Some(Form::Devices { end_all: true }) => self.end_all(window, cx),
            Some(Form::Delete) => self.delete(window, cx),
            Some(
                Form::TotpManage
                | Form::Codes(_)
                | Form::KitSecret(_)
                | Form::AddPhone(_)
                | Form::Devices { end_all: false },
            )
            | None => {}
        }
    }

    /// Sends the open form's request; `then` runs with a success while the
    /// page still shows this visit, a refusal says why under the form.
    fn send<T: Done, F>(
        &mut self,
        work: impl FnOnce(Arc<dyn AccountApi>) -> F,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = AccountResult<T>> + Send + 'static,
    {
        if !self.begin(cx) {
            return;
        }
        let session = self.session;
        self.call(
            work,
            move |this, answer, current, window, cx| {
                // Told on the next visit when the user left this one.
                if let (Ok(done), Some(session)) = (&answer, session)
                    && done.others_stay()
                {
                    this.others_stay.insert(session);
                }
                if !current {
                    return;
                }
                this.busy = false;
                match answer {
                    Ok(v) => then(this, v, window, cx),
                    Err(e) => this.refused(e, window, cx),
                }
            },
            window,
            cx,
        );
    }

    /// Marks the form's request as out; without a session to send it on it
    /// fails at once.
    fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.api.is_none() {
            self.refuse(problem(AccountError::Failed), cx);
            return false;
        }
        self.busy = true;
        if let Some(session) = self.session {
            self.others_stay.remove(&session);
        }
        true
    }

    /// [`Self::send`] for a request that answers with a secret shown once.
    /// The old one stops working when the server answers, so the new one is
    /// kept even when this page or its window is gone by then.
    fn send_for_secret<F>(
        &mut self,
        kind: SecretKind,
        work: impl FnOnce(Arc<dyn AccountApi>) -> F,
        window: &Window,
        cx: &mut Context<Self>,
    ) where
        F: Future<Output = AccountResult<SecretString>> + Send + 'static,
    {
        if !self.begin(cx) {
            return;
        }
        let Some(api) = &self.api else { return };
        self.awaits_secret = true;
        let task = ask(&*self.actions, work(Arc::clone(api)), cx);
        let (visit, whose, handle) = (self.visit, self.whose(cx), window.window_handle());
        expect(1, cx);
        cx.spawn(async move |this, cx| {
            let mut answer = Some(task.await);
            handle
                .update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| {
                        if this.visit != visit {
                            return;
                        }
                        this.busy = false;
                        this.awaits_secret = false;
                        match answer.take() {
                            Some(Ok(secret)) => this.show_secret(kind, secret, window, cx),
                            Some(Err(e)) => this.refused(e, window, cx),
                            None => {}
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .ok();
            if let Some(Ok(secret)) = answer {
                cx.update(|cx| keep(kind, whose, secret, cx));
            }
            cx.update(|cx| expect(-1, cx));
        })
        .detach();
    }

    fn show_secret(
        &mut self,
        kind: SecretKind,
        secret: SecretString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = match kind {
            SecretKind::Codes => Form::Codes(secret),
            SecretKind::Kit => {
                self.kit = Load::Ready(RecoveryKitStatus {
                    enrolled: true,
                    used_at: None,
                });
                Form::KitSecret(secret)
            }
        };
        self.secret_of = self.whose(cx);
        self.open(form, window, cx);
        on_page(cx.weak_entity(), cx);
    }

    fn refused(&mut self, e: AccountError, window: &mut Window, cx: &mut Context<Self>) {
        if e == AccountError::TotpChanged {
            self.close_form(window, cx);
            self.finish(Row::TwoFactor, Key::AccountTwoFactorChanged, cx);
            self.load(Part::TwoFactor, window, cx);
        } else if e == AccountError::Unconfirmed {
            if let Some(Form::TotpSetup(setup)) = &mut self.form {
                setup.unconfirmed = true;
            }
            let (line, part) = match self.form {
                Some(Form::Password) => (Key::AccountPasswordUnconfirmed, None),
                Some(Form::TotpSetup(_)) => {
                    (Key::AccountTwoFactorOnUnconfirmed, Some(Part::TwoFactor))
                }
                Some(Form::TotpOff) => (Key::AccountTwoFactorOffUnconfirmed, Some(Part::TwoFactor)),
                Some(Form::NewCodes) => (Key::AccountCodesUnconfirmed, None),
                Some(Form::KitStart) => (Key::AccountKitUnconfirmed, Some(Part::Kit)),
                _ => (Key::AccountUnconfirmed, None),
            };
            self.refuse(line, cx);
            if let Some(part) = part {
                self.load(part, window, cx);
            }
        } else {
            self.refuse(problem(e), cx);
        }
    }

    /// Shows `line` under `row` for a while.
    fn finish(&mut self, row: Row, line: Key, cx: &mut Context<Self>) {
        self.done = Some((row, line));
        self.done_count += 1;
        let count = self.done_count;
        let timer = cx.background_executor().timer(DONE);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if this.done_count == count {
                    this.done = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// After a change that signs the other devices out.
    fn changed(
        &mut self,
        changed: Changed,
        row: Row,
        line: Key,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_form(window, cx);
        if !changed.others_stay {
            self.finish(row, line, cx);
        }
        self.load(Part::Devices, window, cx);
    }

    /// The username. The server entry's name is the user bar's, which is
    /// the display name when there is one.
    fn own_name(&self, cx: &gpui::App) -> String {
        let models = self.models.read(cx);
        let entry = (models.servers.read(cx).entries().iter())
            .find(|e| e.session.is_some() && e.session == self.session);
        let username = entry.and_then(|e| models.username(e.session?, e.user?, cx));
        username
            .or_else(|| entry.and_then(|e| e.user_name.clone()))
            .map(|n| n.to_string())
            .unwrap_or_default()
    }

    /// Whether the user bar shows `username`, so follows a change of it.
    fn bar_shows(&self, username: &str, cx: &gpui::App) -> bool {
        (self.models.read(cx).servers.read(cx).entries().iter())
            .find(|e| e.session.is_some() && e.session == self.session)
            .is_some_and(|e| e.user_name.as_deref() == Some(username))
    }

    fn submit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.name.value(cx).trim().to_owned();
        let Some(session) = self.session else { return };
        let old = self.own_name(cx);
        if typed == old {
            self.close_form(window, cx);
            return;
        }
        let typed = match check_new_username(&typed) {
            Ok(name) => name,
            Err(e) => return self.refuse(name_problem(e), cx),
        };
        if !self.begin(cx) {
            return;
        }
        let follows = self.bar_shows(&old, cx);
        let sent = typed.clone();
        self.call(
            |api| async move { api.change_username(sent).await },
            move |this, answer, current, window, cx| {
                // The name changed on the server, whatever shows now.
                if answer.is_ok() && follows {
                    let servers = this.models.read(cx).servers.clone();
                    servers.update(cx, |s, cx| {
                        if s.set_user_name(session, &typed) {
                            cx.notify();
                        }
                    });
                }
                if !current {
                    return;
                }
                this.busy = false;
                match answer {
                    Ok(()) => {
                        this.close_form(window, cx);
                        this.finish(Row::Name, Key::AccountNameChanged, cx);
                    }
                    Err(e) => this.refused(e, window, cx),
                }
            },
            window,
            cx,
        );
    }

    fn start_two_factor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.take_password(window, cx) else {
            return;
        };
        let again = password.clone();
        self.send(
            |api| async move { api.start_totp(password).await },
            |this, setup, window, cx| {
                let setup = Form::TotpSetup(Box::new(Setup::new(again, setup)));
                this.open(setup, window, cx);
            },
            window,
            cx,
        );
    }

    fn confirm_two_factor(
        &mut self,
        password: SecretString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let code: String = (self.code.value(cx).chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            self.refuse(Key::AccountTwoFactorCodeInvalid, cx);
            return;
        }
        self.code.set_value("", window, cx);
        let code = SecretString::from(code);
        self.send(
            |api| async move { api.confirm_totp(password, code).await },
            |this, done, window, cx| {
                this.two_factor = Load::Ready(true);
                this.changed(done, Row::TwoFactor, Key::AccountTwoFactorNowOn, window, cx);
            },
            window,
            cx,
        );
    }

    fn end_two_factor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.take_password(window, cx) else {
            return;
        };
        self.send(
            |api| async move { api.disable_totp(password).await },
            |this, done, window, cx| {
                this.two_factor = Load::Ready(false);
                this.changed(
                    done,
                    Row::TwoFactor,
                    Key::AccountTwoFactorNowOff,
                    window,
                    cx,
                );
            },
            window,
            cx,
        );
    }

    fn new_codes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.take_password(window, cx) else {
            return;
        };
        self.send_for_secret(
            SecretKind::Codes,
            |api| async move { Ok(lines(&api.new_recovery_codes(password).await?)) },
            window,
            cx,
        );
    }

    fn new_kit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.take_password(window, cx) else {
            return;
        };
        self.send_for_secret(
            SecretKind::Kit,
            |api| async move { api.new_recovery_kit(password).await },
            window,
            cx,
        );
    }

    fn change_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (old, new) = (self.password.value(cx), self.new_password.value(cx));
        if old.is_empty() {
            return self.refuse(Key::AccountPasswordEnterOld, cx);
        }
        if new.chars().count() < MIN_PASSWORD_CHARS {
            return self.refuse(Key::AccountPasswordShort, cx);
        }
        if new != self.confirm.value(cx) {
            return self.refuse(Key::AccountPasswordMismatch, cx);
        }
        let (old, new) = (
            SecretString::from(old.to_string()),
            SecretString::from(new.to_string()),
        );
        let revoke = self.revokes_tokens();
        self.send(
            move |api| async move { api.change_password(old, new, revoke).await },
            move |this, done, window, cx| {
                this.changed(done, Row::Password, Key::AccountPasswordChanged, window, cx);
                if revoke {
                    this.load(Part::Tokens, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// Whether the password form offers to revoke API tokens: not when the
    /// server said there are none.
    fn offers_tokens(&self) -> bool {
        !matches!(&self.tokens, Load::Unavailable)
            && !matches!(&self.tokens, Load::Ready(t) if t.is_empty())
    }

    fn revokes_tokens(&self) -> bool {
        self.revoke_tokens && self.offers_tokens()
    }

    fn end_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(
            |api| async move { api.sign_out_everywhere().await },
            |this, this_too, window, cx| {
                // With this device signed out the app leaves the server.
                if !this_too {
                    this.form = Some(Form::Devices { end_all: false });
                    this.load(Part::Devices, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(password) = self.take_password(window, cx) else {
            return;
        };
        self.send(
            |api| async move { api.delete(password).await },
            |this, (), window, cx| this.close_form(window, cx),
            window,
            cx,
        );
    }

    /// Signs one device out; its row goes at once and comes back when the
    /// server refuses.
    pub fn sign_out_device(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = take_row(&mut self.devices, |d| d.id == id) else {
            return;
        };
        self.call(
            move |api| async move { api.sign_out_device(id).await },
            |this, answer, current, _, cx| match answer {
                _ if !current => {}
                Ok(()) => this.finish(Row::Devices, Key::AccountSignedInEnded, cx),
                Err(AccountError::NotFound) => {}
                Err(_) => {
                    put_back(&mut this.devices, gone, |a, b| a.id == b.id);
                    this.problem = Some(Key::AccountSignedInEndFailed);
                }
            },
            window,
            cx,
        );
        self.problem = None;
        cx.notify();
    }

    /// Revokes one API token, as [`Self::sign_out_device`].
    pub fn revoke_token(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(gone) = take_row(&mut self.tokens, |t| t.id == id) else {
            return;
        };
        self.call(
            move |api| async move { api.revoke_api_token(id).await },
            |this, answer, current, _, cx| match answer {
                _ if !current => {}
                Ok(()) => this.finish(Row::Devices, Key::AccountTokensRevoked, cx),
                Err(AccountError::NotFound) => {}
                Err(_) => {
                    put_back(&mut this.tokens, gone, |a, b| a.id == b.id);
                    this.problem = Some(Key::AccountTokensRevokeFailed);
                }
            },
            window,
            cx,
        );
        self.problem = None;
        cx.notify();
    }

    /// Copies one of the form's secrets.
    fn copy(&mut self, what: Copy, cx: &mut Context<Self>) {
        let text = match (&self.form, what) {
            (Some(Form::TotpSetup(setup)), Copy::Key) => setup.key.as_ref(),
            (Some(Form::TotpSetup(setup)), Copy::Codes) => Some(&setup.codes),
            (Some(Form::Codes(text) | Form::KitSecret(text)), _) => Some(text),
            _ => None,
        };
        let Some(text) = text else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(text.expose_secret().to_owned()));
        self.copied = Some(what);
        self.copied_count += 1;
        let count = self.copied_count;
        let timer = cx.background_executor().timer(COPIED);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if this.copied_count == count {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Setup {
    fn new(password: SecretString, setup: TotpSetup) -> Self {
        let uri = setup.uri.expose_secret();
        Self {
            password,
            key: setup_key(uri).map(SecretString::from),
            qr: QrCode::new(uri),
            codes: lines(&setup.backup_codes),
            unconfirmed: false,
            uri: setup.uri,
        }
    }
}

/// What a form's request answers with.
trait Done: Send + 'static {
    /// The change is made, but the other devices are still signed in.
    fn others_stay(&self) -> bool {
        false
    }
}

impl Done for Changed {
    fn others_stay(&self) -> bool {
        self.others_stay
    }
}
impl Done for TotpSetup {}
impl Done for bool {}
impl Done for () {}

/// One secret per line.
fn lines(secrets: &[SecretString]) -> SecretString {
    let lines: Vec<&str> = secrets.iter().map(|s| s.expose_secret()).collect();
    SecretString::from(lines.join("\n"))
}

/// The key an `otpauth://` link carries, for typing it in by hand.
fn setup_key(uri: &str) -> Option<String> {
    let (_, query) = uri.split_once('?')?;
    let key = query
        .split('&')
        .find_map(|p| {
            p.split_once('=')
                .filter(|(k, _)| k.eq_ignore_ascii_case("secret"))
        })?
        .1;
    // Base32: anything else (an escape, a fragment) is no key to type.
    (!key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| key.to_ascii_uppercase())
}

/// The key in groups of four, as authenticator apps show it.
fn grouped(key: &str) -> String {
    let mut out = String::with_capacity(key.len() + key.len() / 4);
    for (i, c) in key.chars().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Takes the row `which` out of a loaded list, with its place.
fn take_row<T>(list: &mut Load<Vec<T>>, which: impl Fn(&T) -> bool) -> Option<(usize, T)> {
    let Load::Ready(rows) = list else { return None };
    let at = rows.iter().position(which)?;
    Some((at, rows.remove(at)))
}

/// Puts a row back where it was, unless a newer listing has it already or
/// is on its way.
fn put_back<T>(list: &mut Load<Vec<T>>, gone: (usize, T), same: impl Fn(&T, &T) -> bool) {
    if let Load::Ready(rows) = list {
        let (at, row) = gone;
        if !rows.iter().any(|r| same(r, &row)) {
            rows.insert(at.min(rows.len()), row);
        }
    }
}

/// The line for a refusal.
fn problem(e: AccountError) -> Key {
    match e {
        AccountError::WrongPassword => Key::AccountSecurityWrongPassword,
        AccountError::NewPassword => Key::AccountPasswordRefused,
        AccountError::WrongCode => Key::AccountTwoFactorCodeWrong,
        AccountError::SetupExpired => Key::AccountTwoFactorExpired,
        AccountError::TotpChanged => Key::AccountTwoFactorChanged,
        AccountError::TotpRequired => Key::AccountTwoFactorRequired,
        AccountError::LastAdmin => Key::AccountDeleteLastAdmin,
        AccountError::NameTaken => Key::AccountNameTaken,
        AccountError::NameRefused => Key::AccountNameRefused,
        AccountError::TimedOut => Key::ProfileTimedOut,
        AccountError::RateLimited => Key::AccountSecurityTooMany,
        AccountError::Unconfirmed => Key::AccountUnconfirmed,
        _ => Key::AccountSecurityFailed,
    }
}

/// The line for a name the client's own check refuses.
fn name_problem(e: UsernameError) -> Key {
    match e {
        UsernameError::Reserved => Key::AccountNameReserved,
        UsernameError::Invisible => Key::AccountNameInvisible,
        UsernameError::Start => Key::AccountNameStart,
        UsernameError::Char => Key::AccountNameChars,
        UsernameError::MarkPlacement => Key::AccountNameMark,
        UsernameError::MarkStack => Key::AccountNameMarks,
        _ => Key::AccountNameLength,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_comes_out_of_the_setup_link() {
        let uri = "otpauth://totp/OwnCord:ann?issuer=OwnCord&secret=jbswy3dpehpk3pxp&digits=6";
        let key = setup_key(uri).unwrap();
        assert_eq!(key, "JBSWY3DPEHPK3PXP");
        assert_eq!(grouped(&key), "JBSW Y3DP EHPK 3PXP");
        assert_eq!(setup_key("otpauth://totp/x?issuer=OwnCord"), None);
        assert_eq!(setup_key("otpauth://totp/x?secret="), None);
        assert_eq!(setup_key("otpauth://totp/x?secret=a%20b"), None);
    }

    #[test]
    fn a_refused_row_goes_back_to_its_place_once() {
        let mut list = Load::Ready(vec![1, 2, 3]);
        let gone = take_row(&mut list, |n| *n == 2).unwrap();
        assert_eq!(list, Load::Ready(vec![1, 3]));
        put_back(&mut list, gone, i32::eq);
        assert_eq!(list, Load::Ready(vec![1, 2, 3]));
        // A newer listing already holds it.
        put_back(&mut list, (0, 2), i32::eq);
        assert_eq!(list, Load::Ready(vec![1, 2, 3]));
        assert_eq!(take_row(&mut Load::<Vec<i32>>::Loading, |_| true), None);
    }
}
