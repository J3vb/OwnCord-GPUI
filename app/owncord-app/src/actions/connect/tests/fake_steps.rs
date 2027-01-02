//! Sign-in steps answered from queues, in place of the server.

use super::*;

pub(super) enum Password {
    Totp,
    SignedIn,
    Cert(&'static str),
    Fail,
    Refused,
    Busy,
    WebPage,
}

#[derive(Clone)]
pub(super) enum Connect {
    Ok,
    /// Connected as the client's next session: ids are never reused.
    Next,
    SignOutPending,
    Fail,
}

/// The answer about a kept session; none is kept once these run out.
pub(super) enum Session {
    Live,
    Cert(&'static str),
    Unreachable,
    Busy,
}

/// The answer to a call that is not a sign-in.
pub(super) enum Account {
    Ok,
    SignedIn,
    Cert(&'static str),
    Refused,
}

/// Steps answered from queues; the code step is the real challenge
/// over an endpoint that accepts any code.
pub(super) struct FakeSteps {
    pub(super) flow: SignInFlow,
    pub(super) sessions: Mutex<VecDeque<Session>>,
    /// A session token was kept, which nobody asked the server about.
    pub(super) has_token: Mutex<bool>,
    pub(super) password: Mutex<VecDeque<Password>>,
    pub(super) connect: Mutex<VecDeque<Connect>>,
    pub(super) trusted: Mutex<Vec<String>>,
    pub(super) forgotten: Mutex<Vec<(String, Vec<i64>)>>,
    /// Passwords the password step was given.
    pub(super) typed: Mutex<Vec<String>>,
    /// The fake keychain's remembered passwords.
    pub(super) kept: Mutex<std::collections::HashMap<(String, i64), String>>,
    /// The fake keychain does not answer.
    pub(super) locked: Mutex<bool>,
    /// What `server_info`, `register` and `recover` meet, and which was
    /// called.
    pub(super) account: Mutex<VecDeque<Account>>,
    pub(super) asked: Mutex<Vec<&'static str>>,
    /// The number each scanned code is answered with.
    pub(super) claims: Mutex<VecDeque<&'static str>>,
    /// What each `connect` was told about remembering the account.
    pub(super) remembered: Mutex<Vec<bool>>,
    /// Sign-ins a later start was asked to remove.
    pub(super) removed: Mutex<Vec<(String, i64)>>,
    /// Tokens moved out of the keychain, to last this run only.
    pub(super) run_only: Mutex<Vec<(String, i64)>>,
    /// Sessions of sign-ins that never connected, ended.
    pub(super) ended: Mutex<u32>,
    /// Steps that answer only once their sender is used.
    pub(super) held: Mutex<std::collections::HashMap<&'static str, Release>>,
    /// What a server says about itself with its health, and its icon.
    pub(super) info: Mutex<Option<ServerInfo>>,
    pub(super) icon: Mutex<Vec<u8>>,
}

impl FakeSteps {
    pub(super) fn new(password: Vec<Password>, connect: Vec<Connect>) -> Arc<Self> {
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
            claims: Mutex::default(),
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
    pub(super) fn hold(&self, step: &'static str) -> tokio::sync::oneshot::Sender<()> {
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
                "chat.example",
                fp,
                None,
            ))),
            Some(Account::Refused) | None => Err(owncord_client::test_support::refused_password()),
        }
    }

    pub(super) async fn signed() -> SignedIn {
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

    fn claim_device_code<'a>(
        &'a self,
        _target: &'a Target,
        _code: SecretString,
    ) -> StepFuture<'a, Result<DeviceCodeClaimed, FlowError>> {
        self.asked.lock().unwrap().push("claim");
        let number = self.claims.lock().unwrap().pop_front();
        Box::pin(std::future::ready(match number {
            Some(number) => Ok(DeviceCodeClaimed {
                secret: "collects".into(),
                number: number.to_owned(),
                username: "alex".to_owned(),
            }),
            None => Err(FlowError::Client(ClientError::Busy)),
        }))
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
                    "chat.example",
                    fp,
                    None,
                ))),
                Some(Password::Refused) => Err(owncord_client::test_support::refused_password()),
                Some(Password::Busy) => Err(owncord_client::test_support::busy_server(20)),
                Some(Password::WebPage) => Err(owncord_client::test_support::web_page()),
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
                    "chat.example",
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
                    token_saved: remembered,
                    last_channel: None,
                    drafts: Vec::new(),
                    unsent_trouble: None,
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

    fn keep_session<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        let mut run_only = self.run_only.lock().unwrap();
        let held = run_only
            .iter()
            .position(|t| *t == (key.to_owned(), user.get()));
        Box::pin(std::future::ready(
            held.map(|at| run_only.remove(at)).is_some(),
        ))
    }

    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        let account = (key.to_owned(), user.get());
        self.kept.lock().unwrap().remove(&account);
        Box::pin(std::future::ready(true))
    }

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

    fn forget_accounts<'a>(&'a self, key: &'a str, users: &'a [UserId]) -> StepFuture<'a, Removed> {
        self.forgotten
            .lock()
            .unwrap()
            .push((key.to_owned(), users.iter().map(|u| u.get()).collect()));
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

    fn saved_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, SavedPassword> {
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
