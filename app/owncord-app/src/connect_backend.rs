//! `ConnectBackend` over the client's sign-in flow: each step runs on tokio
//! and resolves on the UI thread. The pending secrets (password for a step
//! resumed after a certificate prompt, the TOTP challenge, the signed-in
//! token while a sign-out finishes) stay here, never in view state.

use std::sync::{Arc, Mutex, PoisonError};

use feat_connect::{BackendStep, CertPrompt, ConnectBackend, SignInRequest, SignedInfo, StepTask};
use gpui::{App, SharedString};
use owncord_bridge::spawn_tokio;
use owncord_client::types::{FailureKind, PendingCert, SecretString};
use owncord_client::{
    ClientHandle, FlowError, Retry, SignInFlow, SignInStep, SignedIn, Target, TotpChallenge,
};
use tokio::sync::OnceCell;

#[derive(Default)]
struct Pending {
    target: Option<Target>,
    password: Option<(String, SecretString)>,
    totp: Option<TotpChallenge>,
    signed: Option<SignedIn>,
    cert: Option<PendingCert>,
}

/// The production backend.
#[derive(Clone)]
pub struct ClientConnect {
    flow: Arc<OnceCell<SignInFlow>>,
    client: ClientHandle,
    pending: Arc<Mutex<Pending>>,
}

impl ClientConnect {
    /// A backend over `client`; the keychain opens on first use.
    pub fn new(client: ClientHandle) -> Self {
        Self {
            flow: Arc::new(OnceCell::new()),
            client,
            pending: Arc::new(Mutex::new(Pending::default())),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut Pending) -> R) -> R {
        f(&mut self.pending.lock().unwrap_or_else(PoisonError::into_inner))
    }

    async fn flow(&self) -> &SignInFlow {
        self.flow.get_or_init(SignInFlow::open_default).await
    }

    fn spawn(
        &self,
        cx: &App,
        step: impl Future<Output = Result<BackendStep, FailureKind>> + Send + 'static,
    ) -> StepTask {
        let task = spawn_tokio(cx, step);
        cx.background_executor()
            .spawn(async move { task.await.unwrap_or(Err(FailureKind::Session)) })
    }

    fn fail(&self, e: &FlowError) -> FailureKind {
        if let FlowError::Certificate(p) = e {
            self.with(|s| s.cert = Some(p.clone()));
        }
        e.kind()
    }

    fn cert_step(&self, e: &FlowError) -> Option<BackendStep> {
        let FlowError::Certificate(p) = e else {
            return None;
        };
        self.with(|s| s.cert = Some(p.clone()));
        Some(BackendStep::Certificate(CertPrompt {
            host: SharedString::from(p.server_key().as_str().to_owned()),
            fingerprint: SharedString::from(p.fingerprint().to_owned()),
            previous: p.previous().map(|v| SharedString::from(v.to_owned())),
        }))
    }

    async fn password_step(
        self,
        username: String,
        password: SecretString,
    ) -> Result<BackendStep, FailureKind> {
        let Some(target) = self.with(|s| s.target.clone()) else {
            return Err(FailureKind::Address);
        };
        self.with(|s| s.password = Some((username.clone(), password.clone())));
        let step = self
            .flow()
            .await
            .password(&target, username, password)
            .await;
        match step {
            Ok(step) => self.after_sign_in(step).await,
            Err(e) => self.cert_step(&e).ok_or_else(|| self.fail(&e)),
        }
    }

    async fn after_sign_in(self, step: SignInStep) -> Result<BackendStep, FailureKind> {
        self.with(|s| s.password = None);
        match step {
            SignInStep::NeedsTotp(challenge) => {
                self.with(|s| s.totp = Some(challenge));
                Ok(BackendStep::NeedsTotp)
            }
            SignInStep::SignedIn(signed) => self.connect(signed).await,
        }
    }

    async fn connect(self, signed: SignedIn) -> Result<BackendStep, FailureKind> {
        let Some(target) = self.with(|s| s.target.clone()) else {
            return Err(FailureKind::Session);
        };
        match self
            .flow()
            .await
            .connect(&self.client, &target, signed)
            .await
        {
            Ok(done) => {
                self.with(|s| *s = Pending::default());
                Ok(BackendStep::Connected(SignedInfo {
                    session: done.session,
                    server: done.server.into(),
                    user_name: done.user_name.map(Into::into),
                }))
            }
            Err(retry) => {
                let Retry { state, error } = *retry;
                if error.kind() == FailureKind::SignOutPending {
                    self.with(|s| s.signed = Some(state));
                    return Ok(BackendStep::SigningOut);
                }
                Err(self.fail(&error))
            }
        }
    }
}

impl ConnectBackend for ClientConnect {
    fn sign_in(&self, request: SignInRequest, cx: &mut App) -> StepTask {
        let this = self.clone();
        self.spawn(cx, async move {
            this.with(|s| *s = Pending::default());
            let target = this
                .flow()
                .await
                .target(&request.address)
                .map_err(|e| e.kind())?;
            this.with(|s| s.target = Some(target));
            this.password_step(request.username, request.password).await
        })
    }

    fn verify_totp(&self, code: SecretString, cx: &mut App) -> StepTask {
        let this = self.clone();
        self.spawn(cx, async move {
            let Some(challenge) = this.with(|s| s.totp.take()) else {
                return Err(FailureKind::Session);
            };
            match this.flow().await.totp(challenge, code).await {
                Ok(step) => this.after_sign_in(step).await,
                Err(retry) => {
                    let Retry { state, error } = *retry;
                    this.with(|s| s.totp = Some(state));
                    Err(this.fail(&error))
                }
            }
        })
    }

    fn trust_certificate(&self, cx: &mut App) -> StepTask {
        let this = self.clone();
        self.spawn(cx, async move {
            let Some(cert) = this.with(|s| s.cert.take()) else {
                return Err(FailureKind::Certificate);
            };
            this.flow().await.trust(&cert).map_err(|e| e.kind())?;
            match this.with(|s| s.password.take()) {
                Some((username, password)) => this.password_step(username, password).await,
                None => Err(FailureKind::Certificate),
            }
        })
    }

    fn retry_connect(&self, cx: &mut App) -> StepTask {
        let this = self.clone();
        self.spawn(cx, async move {
            match this.with(|s| s.signed.take()) {
                Some(signed) => this.connect(signed).await,
                None => Err(FailureKind::Session),
            }
        })
    }

    fn abandon(&self) {
        self.with(|s| *s = Pending::default());
    }
}
