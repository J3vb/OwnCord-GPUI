//! The steps of [`SignInFlow`] as a trait, so tests can stand in for it.

use std::future::Future;
use std::pin::Pin;

use owncord_proto::payloads::{DeviceCodeClaimed, DeviceCodeOpened, DeviceCodeOutcome, ServerInfo};
use owncord_proto::{SessionId, UserId};
use owncord_transport::{PendingCert, TransportError};
use secrecy::SecretString;

use super::{
    Connected, FlowError, Removed, Retry, SavedPassword, SecretStore, ServerHealth, SignInFlow,
    Target,
};
use crate::client::ClientHandle;
use crate::error::ClientError;
use crate::signin::{RegisterStep, Registration, SignInStep, SignedIn, TotpChallenge};

/// A boxed `Send` future.
pub type StepFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The flow steps [`SignIns`](super::SignIns) drives: [`SignInFlow`] in the
/// app, a fake in tests.
pub trait SignInSteps: Send + Sync + 'static {
    /// See [`SignInFlow::target`].
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::target`].
    fn target(&self, address: &str) -> Result<Target, FlowError>;
    /// See [`SignInFlow::password`].
    fn password<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        password: SecretString,
    ) -> StepFuture<'a, Result<SignInStep, FlowError>>;
    /// See [`SignInFlow::register`].
    fn register<'a>(
        &'a self,
        target: &'a Target,
        registration: Registration,
    ) -> StepFuture<'a, Result<RegisterStep, FlowError>>;
    /// See [`SignInFlow::recover`].
    fn recover<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepFuture<'a, Result<SignedIn, FlowError>>;
    /// See [`SignInFlow::server_info`].
    fn server_info<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<ServerInfo, FlowError>>;
    /// Opens a request to be signed in by a phone.
    fn open_device_code<'a>(
        &'a self,
        _target: &'a Target,
    ) -> StepFuture<'a, Result<DeviceCodeOpened, FlowError>> {
        Box::pin(std::future::ready(Err(no_route())))
    }
    /// Asks how the request behind `secret` stands.
    fn poll_device_code<'a>(
        &'a self,
        _target: &'a Target,
        _secret: SecretString,
    ) -> StepFuture<'a, Result<DeviceCodeOutcome, FlowError>> {
        Box::pin(std::future::ready(Err(no_route())))
    }
    /// Joins the request behind a code a signed-in PC shows.
    fn claim_device_code<'a>(
        &'a self,
        _target: &'a Target,
        _code: SecretString,
    ) -> StepFuture<'a, Result<DeviceCodeClaimed, FlowError>> {
        Box::pin(std::future::ready(Err(no_route())))
    }
    /// See [`SignInFlow::kept_session`].
    fn kept_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        remembered: bool,
    ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>>;
    /// See [`SignInFlow::unasked_session`].
    fn unasked_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        username: String,
    ) -> StepFuture<'a, Option<SignedIn>>;
    /// See [`SignInFlow::totp`].
    fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>>;
    /// See [`SignInFlow::trust`].
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::trust`].
    fn trust(&self, pending: &PendingCert) -> Result<(), FlowError>;
    /// See [`SignInFlow::ready`].
    fn ready<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        user: Option<UserId>,
    ) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::connect`].
    fn connect<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        signed: SignedIn,
        remembered: bool,
    ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>>;
    /// See [`SignInFlow::drop_held`].
    fn drop_held(&self, key: &str, user: UserId);
    /// See [`SignInFlow::remove_login`].
    fn remove_login<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        live: bool,
    ) -> StepFuture<'a, Removed>;
    /// See [`SignInFlow::drop_password`].
    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::keep_session`].
    fn keep_session<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::end_run_sessions`].
    fn end_run_sessions(&self) -> StepFuture<'_, ()>;
    /// See [`SignInFlow::end_session`].
    fn end_session<'a>(&'a self, target: &'a Target, signed: SignedIn) -> StepFuture<'a, ()>;
    /// See [`SignInFlow::remove_sign_in`].
    fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, Removed>;
    /// See [`SignInFlow::forget_accounts`].
    fn forget_accounts<'a>(&'a self, key: &'a str, users: &'a [UserId]) -> StepFuture<'a, Removed>;
    /// See [`SignInFlow::health`].
    fn health<'a>(&'a self, address: &'a str)
    -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)>;
    /// See [`SignInFlow::server_icon`].
    fn server_icon<'a>(&'a self, target: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>>;
    /// See [`SignInFlow::saved_password`].
    fn saved_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, SavedPassword>;
    /// See [`SignInFlow::save_password`].
    fn save_password<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        password: SecretString,
    ) -> StepFuture<'a, bool>;
    /// See [`SignInFlow::secret_store`].
    fn secret_store(&self) -> StepFuture<'_, SecretStore> {
        Box::pin(std::future::ready(SecretStore::Keychain))
    }
    /// See [`SignInFlow::keep_in_files`].
    fn keep_in_files(&self) -> StepFuture<'_, SecretStore> {
        self.secret_store()
    }
    /// See [`SignInFlow::identity_key`].
    fn identity_key<'a>(
        &'a self,
        _client: &'a ClientHandle,
        _session: SessionId,
        _account: (&'a str, UserId),
    ) -> StepFuture<'a, Result<(), ClientError>> {
        Box::pin(std::future::ready(Err(ClientError::VoiceNotReady)))
    }
}

/// The answer of a server that cannot do it.
fn no_route() -> FlowError {
    FlowError::Transport(TransportError::Http {
        status: 404,
        api_code: None,
    })
}

impl SignInSteps for SignInFlow {
    fn target(&self, address: &str) -> Result<Target, FlowError> {
        SignInFlow::target(self, address)
    }

    fn password<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        password: SecretString,
    ) -> StepFuture<'a, Result<SignInStep, FlowError>> {
        Box::pin(SignInFlow::password(self, target, username, password))
    }

    fn register<'a>(
        &'a self,
        target: &'a Target,
        registration: Registration,
    ) -> StepFuture<'a, Result<RegisterStep, FlowError>> {
        Box::pin(SignInFlow::register(self, target, registration))
    }

    fn recover<'a>(
        &'a self,
        target: &'a Target,
        username: String,
        secret: SecretString,
        new_password: SecretString,
    ) -> StepFuture<'a, Result<SignedIn, FlowError>> {
        Box::pin(SignInFlow::recover(
            self,
            target,
            username,
            secret,
            new_password,
        ))
    }

    fn server_info<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<ServerInfo, FlowError>> {
        Box::pin(SignInFlow::server_info(self, target))
    }

    fn open_device_code<'a>(
        &'a self,
        target: &'a Target,
    ) -> StepFuture<'a, Result<DeviceCodeOpened, FlowError>> {
        Box::pin(async move { Ok(target.transport.open_device_code().await?) })
    }

    fn poll_device_code<'a>(
        &'a self,
        target: &'a Target,
        secret: SecretString,
    ) -> StepFuture<'a, Result<DeviceCodeOutcome, FlowError>> {
        Box::pin(async move { Ok(target.transport.poll_device_code(secret).await?) })
    }

    fn claim_device_code<'a>(
        &'a self,
        target: &'a Target,
        code: SecretString,
    ) -> StepFuture<'a, Result<DeviceCodeClaimed, FlowError>> {
        Box::pin(async move { Ok(target.transport.claim_device_code(code).await?) })
    }

    fn kept_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        remembered: bool,
    ) -> StepFuture<'a, Result<Option<SignedIn>, FlowError>> {
        Box::pin(SignInFlow::kept_session(self, target, user, remembered))
    }

    fn unasked_session<'a>(
        &'a self,
        target: &'a Target,
        user: UserId,
        username: String,
    ) -> StepFuture<'a, Option<SignedIn>> {
        Box::pin(SignInFlow::unasked_session(self, target, user, username))
    }

    fn totp(
        &self,
        challenge: TotpChallenge,
        code: SecretString,
    ) -> StepFuture<'_, Result<SignInStep, Box<Retry<TotpChallenge>>>> {
        Box::pin(SignInFlow::totp(self, challenge, code))
    }

    fn trust(&self, pending: &PendingCert) -> Result<(), FlowError> {
        SignInFlow::trust(self, pending)
    }

    fn ready<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        user: Option<UserId>,
    ) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::ready(self, client, target, user))
    }

    fn connect<'a>(
        &'a self,
        client: &'a ClientHandle,
        target: &'a Target,
        signed: SignedIn,
        remembered: bool,
    ) -> StepFuture<'a, Result<Connected, Box<Retry<SignedIn>>>> {
        Box::pin(SignInFlow::connect(
            self, client, target, signed, remembered,
        ))
    }

    fn drop_held(&self, key: &str, user: UserId) {
        SignInFlow::drop_held(self, key, user);
    }

    fn remove_login<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        live: bool,
    ) -> StepFuture<'a, Removed> {
        Box::pin(SignInFlow::remove_login(self, key, user, live))
    }

    fn drop_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::drop_password(self, key, user))
    }

    fn keep_session<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::keep_session(self, key, user))
    }

    fn end_run_sessions(&self) -> StepFuture<'_, ()> {
        Box::pin(SignInFlow::end_run_sessions(self))
    }

    fn end_session<'a>(&'a self, target: &'a Target, signed: SignedIn) -> StepFuture<'a, ()> {
        Box::pin(SignInFlow::end_session(self, target, signed))
    }

    fn remove_sign_in<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, Removed> {
        Box::pin(SignInFlow::remove_sign_in(self, key, user))
    }

    fn forget_accounts<'a>(&'a self, key: &'a str, users: &'a [UserId]) -> StepFuture<'a, Removed> {
        Box::pin(SignInFlow::forget_accounts(self, key, users))
    }

    fn health<'a>(
        &'a self,
        address: &'a str,
    ) -> StepFuture<'a, (ServerHealth, Option<ServerInfo>)> {
        Box::pin(SignInFlow::health(self, address))
    }

    fn server_icon<'a>(&'a self, target: &'a Target) -> StepFuture<'a, Result<Vec<u8>, FlowError>> {
        Box::pin(SignInFlow::server_icon(self, target))
    }

    fn saved_password<'a>(&'a self, key: &'a str, user: UserId) -> StepFuture<'a, SavedPassword> {
        Box::pin(SignInFlow::saved_password(self, key, user))
    }

    fn save_password<'a>(
        &'a self,
        key: &'a str,
        user: UserId,
        password: SecretString,
    ) -> StepFuture<'a, bool> {
        Box::pin(SignInFlow::save_password(self, key, user, password))
    }

    fn secret_store(&self) -> StepFuture<'_, SecretStore> {
        Box::pin(SignInFlow::secret_store(self))
    }

    fn keep_in_files(&self) -> StepFuture<'_, SecretStore> {
        Box::pin(SignInFlow::keep_in_files(self))
    }

    fn identity_key<'a>(
        &'a self,
        client: &'a ClientHandle,
        session: SessionId,
        account: (&'a str, UserId),
    ) -> StepFuture<'a, Result<(), ClientError>> {
        Box::pin(SignInFlow::identity_key(self, client, session, account))
    }
}
