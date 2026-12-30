//! The account's security calls: password, two-factor, recovery kit,
//! signed-in devices, API tokens, username and deletion (Settings >
//! Account).
//!
//! An [`Account`] holds the transport and token its session had when it was
//! made, so a call outlives that session: the server drops the socket while
//! it deletes an account, and the answer must still arrive. What else the app
//! does after a change (the saved password, ending the session) goes through
//! [`AccountHooks`], which run before the caller has its answer.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::decode_json;
use owncord_proto::payloads::{
    ApiTokens, ChangePasswordRequest, ConfirmTotpRequest, PartialChangeReply, PasswordRequest,
    RecoveryCodesReply, RecoveryKitReply, RestUser, SignOutEverywhereReply, SignedInDevices,
    TotpSetupReply,
};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use serde_json::json;

use crate::device_codes::add_phone::{AddPhone, AddPhoneApi};

pub use owncord_proto::payloads::{ApiToken, RecoveryKitStatus, SignedInDevice};

/// A boxed `Send` future.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// What an account call gives.
pub type AccountResult<T> = Result<T, AccountError>;

/// Shortest new password the server takes.
pub const MIN_PASSWORD_CHARS: usize = 8;

/// Deleting an account erases its messages and files before it answers.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(60);

const ME: &str = "/api/v1/auth/me";
const PASSWORD: &str = "/api/v1/users/me/password";
const TOTP: &str = "/api/v1/users/me/totp";
const KIT: &str = "/api/v1/users/me/recovery-kit";
const DEVICES: &str = "/api/v1/users/me/sessions";
const TOKENS: &str = "/api/v1/users/me/api-tokens";

/// An account call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AccountError {
    /// The password typed to confirm the change is wrong.
    #[error("wrong password")]
    WrongPassword,
    /// The new password is the old one, or too weak or long.
    #[error("the server refused the new password")]
    NewPassword,
    /// The authenticator code is wrong.
    #[error("wrong code")]
    WrongCode,
    /// The two-factor setup is not waiting any more: start again.
    #[error("the setup expired")]
    SetupExpired,
    /// Two-factor is on (setting it up again) or off (new recovery codes):
    /// it changed on another device.
    #[error("two-factor changed elsewhere")]
    TotpChanged,
    /// This server requires two-factor.
    #[error("two-factor is required by this server")]
    TotpRequired,
    /// The last admin cannot delete their account.
    #[error("the last admin account")]
    LastAdmin,
    /// The username belongs to someone else.
    #[error("the username is taken")]
    NameTaken,
    /// The server refused the username.
    #[error("the server refused the username")]
    NameRefused,
    /// The user is timed out and may not change their name.
    #[error("you are timed out")]
    TimedOut,
    /// This sign-in may not change it: it takes one with the password.
    #[error("a sign-in with the password is needed")]
    PasswordSignIn,
    /// Too many attempts.
    #[error("too many attempts")]
    RateLimited,
    /// The sign-in, token or route is not there.
    #[error("not found")]
    NotFound,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
    /// No usable answer came for a change the server may have made.
    #[error("the change may have been made")]
    Unconfirmed,
}

/// Which route refused, for the answers that differ per route.
#[derive(Clone, Copy)]
enum Route {
    Read,
    Password,
    /// Asks for the password; nothing else is refused.
    Confirm,
    TotpEnable,
    TotpConfirm,
    TotpDisable,
    Codes,
    Name,
    Delete,
}

fn refused(route: Route, e: &TransportError) -> AccountError {
    use owncord_proto::RestErrorCode as Code;
    let changes = !matches!(route, Route::Read | Route::TotpEnable);
    if changes && e.may_have_been_carried_out() {
        return AccountError::Unconfirmed;
    }
    let TransportError::Http { status, api_code } = e else {
        return AccountError::Failed;
    };
    match (route, *status, *api_code) {
        (_, 429, _) => AccountError::RateLimited,
        (Route::Read, 404 | 405, _) => AccountError::NotFound,
        (_, 403, Some(Code::TimedOut)) => AccountError::TimedOut,
        (_, 403, Some(Code::LoginSessionRequired)) => AccountError::PasswordSignIn,
        (Route::Password, 403, _) => AccountError::WrongPassword,
        (Route::Password, 400, _) => AccountError::NewPassword,
        (Route::TotpConfirm, 401, Some(Code::Unauthorized)) => AccountError::WrongCode,
        (Route::TotpConfirm, 400, Some(Code::BadRequest)) => AccountError::SetupExpired,
        (Route::TotpEnable | Route::Codes, 409, _) => AccountError::TotpChanged,
        (Route::TotpDisable, 403, _) => AccountError::TotpRequired,
        (Route::Delete, 403, _) => AccountError::LastAdmin,
        (Route::Name, 409, _) => AccountError::NameTaken,
        (Route::Name, 400, _) => AccountError::NameRefused,
        (
            Route::Confirm
            | Route::TotpEnable
            | Route::TotpConfirm
            | Route::TotpDisable
            | Route::Codes
            | Route::Delete,
            400,
            _,
        ) => AccountError::WrongPassword,
        _ => AccountError::Failed,
    }
}

/// How a change went that also signs the other devices out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changed {
    /// The change is made, but the other devices (or API tokens) could not
    /// be signed out: the user has to do that by hand.
    pub others_stay: bool,
}

/// A two-factor setup waiting for its first code.
#[derive(Debug)]
pub struct TotpSetup {
    /// The `otpauth://` link: the QR code's content.
    pub uri: SecretString,
    /// Codes that sign in without the authenticator app.
    pub backup_codes: Vec<SecretString>,
}

/// The account's security calls. [`Account`] is the production
/// implementation; tests use a fake.
pub trait AccountApi: Send + Sync + 'static {
    /// Whether two-factor is on.
    fn totp_enabled(&self) -> BoxFuture<'_, AccountResult<bool>>;
    /// Changes the password; the other devices are signed out.
    fn change_password(
        &self,
        old: SecretString,
        new: SecretString,
        revoke_api_tokens: bool,
    ) -> BoxFuture<'_, AccountResult<Changed>>;
    /// Starts a two-factor setup.
    fn start_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<TotpSetup>>;
    /// Turns two-factor on with the setup's first code; the other devices
    /// are signed out.
    fn confirm_totp(
        &self,
        password: SecretString,
        code: SecretString,
    ) -> BoxFuture<'_, AccountResult<Changed>>;
    /// Turns two-factor off; the other devices are signed out.
    fn disable_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<Changed>>;
    /// Makes new recovery codes; the old ones stop working.
    fn new_recovery_codes(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<Vec<SecretString>>>;
    /// Whether the account has a recovery kit.
    fn recovery_kit(&self) -> BoxFuture<'_, AccountResult<RecoveryKitStatus>>;
    /// Makes a recovery kit, replacing the one there is.
    fn new_recovery_kit(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<SecretString>>;
    /// The signed-in devices. The server takes a listing as "the user has
    /// seen these", so a device's `unseen` shows in one listing only.
    fn devices(&self) -> BoxFuture<'_, AccountResult<Vec<SignedInDevice>>>;
    /// Signs one device out.
    fn sign_out_device(&self, id: i64) -> BoxFuture<'_, AccountResult<()>>;
    /// Signs every device out; `true` when this one went too.
    fn sign_out_everywhere(&self) -> BoxFuture<'_, AccountResult<bool>>;
    /// The live API tokens.
    fn api_tokens(&self) -> BoxFuture<'_, AccountResult<Vec<ApiToken>>>;
    /// Revokes one API token.
    fn revoke_api_token(&self, id: i64) -> BoxFuture<'_, AccountResult<()>>;
    /// Changes the username (checked by the caller).
    fn change_username(&self, name: String) -> BoxFuture<'_, AccountResult<()>>;
    /// Deletes the account and everything it wrote, now.
    fn delete(&self, password: SecretString) -> BoxFuture<'_, AccountResult<()>>;
    /// The calls that sign a phone in to this account.
    fn phones(&self) -> Option<Arc<dyn AddPhoneApi>> {
        None
    }
}

/// What the app does right after a change went through. Each default does
/// nothing.
pub trait AccountHooks: Send + Sync + 'static {
    /// The password is `new` now.
    fn password_changed(&self, new: &SecretString) -> BoxFuture<'_, ()> {
        let _ = new;
        Box::pin(async {})
    }
    /// The username is `name` now.
    fn username_changed(&self, name: &str) -> BoxFuture<'_, ()> {
        let _ = name;
        Box::pin(async {})
    }
    /// This device's sign-in ended with all the others.
    fn signed_out(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
    /// The account is gone.
    fn deleted(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// The calls over a session's transport and token.
pub struct Account {
    transport: Arc<Transport>,
    token: SecretString,
    hooks: Arc<dyn AccountHooks>,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Account { token: [redacted] }")
    }
}

impl Account {
    /// The calls of the account `token` signs in.
    #[must_use]
    pub fn new(
        transport: Arc<Transport>,
        token: SecretString,
        hooks: Arc<dyn AccountHooks>,
    ) -> Self {
        Self {
            transport,
            token,
            hooks,
        }
    }

    /// Whether the server says it does not know this sign-in any more.
    async fn sign_in_gone(&self) -> bool {
        let me = self.transport.get(ME, Some(&self.token), None).await;
        matches!(
            me,
            Err(TransportError::Http {
                status: 401,
                api_code: Some(owncord_proto::RestErrorCode::Unauthorized),
            })
        )
    }

    async fn read(&self, path: &str) -> AccountResult<Vec<u8>> {
        self.transport
            .get(path, Some(&self.token), None)
            .await
            .map_err(|e| refused(Route::Read, &e))
    }

    async fn post<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
        route: Route,
    ) -> AccountResult<Vec<u8>> {
        self.transport
            .post_json(path, body, Some(&self.token), None)
            .await
            .map_err(|e| refused(route, &e))
    }

    /// [`Self::post`] for a change: the server is given longer to answer.
    async fn change<B: serde::Serialize>(
        &self,
        path: &str,
        body: &B,
        route: Route,
    ) -> AccountResult<Vec<u8>> {
        self.transport
            .post_json_within(path, body, Some(&self.token), CHANGE_TIMEOUT)
            .await
            .map_err(|e| refused(route, &e))
    }

    /// `DELETE` of one row; the caller treats [`AccountError::NotFound`] as
    /// "already gone".
    async fn remove(&self, path: String) -> AccountResult<()> {
        self.transport
            .delete(&path, Some(&self.token), None)
            .await
            .map(drop)
            .map_err(|e| refused(Route::Read, &e))
    }
}

fn decode<T: serde::de::DeserializeOwned>(what: &str, body: &[u8]) -> AccountResult<T> {
    std::str::from_utf8(body)
        .ok()
        .and_then(|text| decode_json(what, text).ok())
        .ok_or(AccountError::Failed)
}

/// A change's answer: empty when all of it was done.
fn changed(body: &[u8]) -> Changed {
    // The change is made whatever the body says, so junk is no failure.
    let partial: PartialChangeReply = decode("account change", body).unwrap_or_default();
    Changed {
        others_stay: !partial.warning.is_empty(),
    }
}

impl AccountApi for Account {
    fn phones(&self) -> Option<Arc<dyn AddPhoneApi>> {
        let (transport, token) = (Arc::clone(&self.transport), self.token.clone());
        Some(Arc::new(AddPhone::new(transport, token)))
    }

    fn totp_enabled(&self) -> BoxFuture<'_, AccountResult<bool>> {
        Box::pin(async move {
            let me: RestUser = decode("account", &self.read(ME).await?)?;
            Ok(me.totp_enabled)
        })
    }

    fn change_password(
        &self,
        old: SecretString,
        new: SecretString,
        revoke_api_tokens: bool,
    ) -> BoxFuture<'_, AccountResult<Changed>> {
        Box::pin(async move {
            let body = ChangePasswordRequest {
                old_password: old,
                new_password: new.clone(),
                revoke_api_tokens,
            };
            let reply = self
                .transport
                .put_json_within(PASSWORD, &body, Some(&self.token), CHANGE_TIMEOUT)
                .await
                .map_err(|e| refused(Route::Password, &e))?;
            self.hooks.password_changed(&new).await;
            Ok(changed(&reply))
        })
    }

    fn start_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<TotpSetup>> {
        Box::pin(async move {
            let body = PasswordRequest { password };
            let reply = self
                .post(&format!("{TOTP}/enable"), &body, Route::TotpEnable)
                .await?;
            let setup: TotpSetupReply = decode("two-factor setup", &reply)?;
            Ok(TotpSetup {
                uri: setup.qr_uri,
                backup_codes: setup.backup_codes,
            })
        })
    }

    fn confirm_totp(
        &self,
        password: SecretString,
        code: SecretString,
    ) -> BoxFuture<'_, AccountResult<Changed>> {
        Box::pin(async move {
            let body = ConfirmTotpRequest { password, code };
            let path = format!("{TOTP}/confirm");
            let reply = self.change(&path, &body, Route::TotpConfirm).await?;
            Ok(changed(&reply))
        })
    }

    fn disable_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<Changed>> {
        Box::pin(async move {
            let body = PasswordRequest { password };
            let reply = self
                .transport
                .delete_json(TOTP, &body, Some(&self.token), Some(CHANGE_TIMEOUT))
                .await
                .map_err(|e| refused(Route::TotpDisable, &e))?;
            Ok(changed(&reply))
        })
    }

    fn new_recovery_codes(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<Vec<SecretString>>> {
        Box::pin(async move {
            let body = PasswordRequest { password };
            let path = format!("{TOTP}/recovery-codes");
            let reply = self.change(&path, &body, Route::Codes).await?;
            // The server has made them, readable here or not.
            let codes: RecoveryCodesReply =
                decode("recovery codes", &reply).map_err(|_| AccountError::Unconfirmed)?;
            Ok(codes.backup_codes)
        })
    }

    fn recovery_kit(&self) -> BoxFuture<'_, AccountResult<RecoveryKitStatus>> {
        Box::pin(async move { decode("recovery kit", &self.read(KIT).await?) })
    }

    fn new_recovery_kit(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<SecretString>> {
        Box::pin(async move {
            let body = PasswordRequest { password };
            let reply = self.change(KIT, &body, Route::Confirm).await?;
            let kit: Option<RecoveryKitReply> = decode("recovery kit", &reply).ok();
            kit.and_then(|k| k.kit_secret)
                .ok_or(AccountError::Unconfirmed)
        })
    }

    fn devices(&self) -> BoxFuture<'_, AccountResult<Vec<SignedInDevice>>> {
        Box::pin(async move {
            let list: SignedInDevices = decode("devices", &self.read(DEVICES).await?)?;
            Ok(list.sessions)
        })
    }

    fn sign_out_device(&self, id: i64) -> BoxFuture<'_, AccountResult<()>> {
        Box::pin(self.remove(format!("{DEVICES}/{id}")))
    }

    fn sign_out_everywhere(&self) -> BoxFuture<'_, AccountResult<bool>> {
        Box::pin(async move {
            let reply = self
                .transport
                .delete(DEVICES, Some(&self.token), None)
                .await
                .map_err(|e| refused(Route::Read, &e))?;
            // It is done whatever the body says, and it covers this sign-in
            // unless the server says otherwise.
            let this_too = decode("sign out everywhere", &reply)
                .map_or(true, |r: SignOutEverywhereReply| r.current_session_revoked);
            if this_too {
                self.hooks.signed_out().await;
            }
            Ok(this_too)
        })
    }

    fn api_tokens(&self) -> BoxFuture<'_, AccountResult<Vec<ApiToken>>> {
        Box::pin(async move {
            let list: ApiTokens = decode("API tokens", &self.read(TOKENS).await?)?;
            Ok(list.tokens)
        })
    }

    fn revoke_api_token(&self, id: i64) -> BoxFuture<'_, AccountResult<()>> {
        Box::pin(self.remove(format!("{TOKENS}/{id}")))
    }

    fn change_username(&self, name: String) -> BoxFuture<'_, AccountResult<()>> {
        Box::pin(async move {
            self.transport
                .patch_json(
                    "/api/v1/users/me",
                    &json!({ "username": name }),
                    Some(&self.token),
                    None,
                )
                .await
                .map_err(|e| refused(Route::Name, &e))?;
            self.hooks.username_changed(&name).await;
            Ok(())
        })
    }

    fn delete(&self, password: SecretString) -> BoxFuture<'_, AccountResult<()>> {
        Box::pin(async move {
            let answer = self
                .transport
                .delete_json(
                    "/api/v1/auth/account",
                    &PasswordRequest { password },
                    Some(&self.token),
                    Some(CHANGE_TIMEOUT),
                )
                .await;
            if let Err(e) = answer {
                // The answer can be lost while the server erases the account,
                // also behind a proxy that gives up first and says so (5xx).
                let answered = matches!(e, TransportError::Http { status, .. } if status < 500);
                // A server that still knows the sign-in may yet be erasing.
                if answered || !self.sign_in_gone().await {
                    return Err(refused(Route::Delete, &e));
                }
            }
            self.hooks.deleted().await;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::RestErrorCode as Code;

    #[test]
    fn a_refusal_reads_by_route() {
        let http = |status, api_code| TransportError::Http { status, api_code };
        let cases = [
            (
                Route::Password,
                403,
                Some(Code::Forbidden),
                AccountError::WrongPassword,
            ),
            (
                Route::Password,
                400,
                Some(Code::InvalidInput),
                AccountError::NewPassword,
            ),
            (
                Route::TotpConfirm,
                401,
                Some(Code::Unauthorized),
                AccountError::WrongCode,
            ),
            (
                Route::TotpConfirm,
                400,
                Some(Code::BadRequest),
                AccountError::SetupExpired,
            ),
            (
                Route::TotpConfirm,
                400,
                Some(Code::InvalidInput),
                AccountError::WrongPassword,
            ),
            (
                Route::TotpDisable,
                403,
                Some(Code::Forbidden),
                AccountError::TotpRequired,
            ),
            (
                Route::Delete,
                403,
                Some(Code::Forbidden),
                AccountError::LastAdmin,
            ),
            (
                Route::Delete,
                400,
                Some(Code::InvalidInput),
                AccountError::WrongPassword,
            ),
            (
                Route::Codes,
                409,
                Some(Code::Conflict),
                AccountError::TotpChanged,
            ),
            (
                Route::Name,
                409,
                Some(Code::Conflict),
                AccountError::NameTaken,
            ),
            (Route::Read, 404, None, AccountError::NotFound),
            (Route::Read, 401, None, AccountError::Failed),
            (
                Route::Confirm,
                429,
                Some(Code::RateLimited),
                AccountError::RateLimited,
            ),
        ];
        for (route, status, code, want) in cases {
            assert_eq!(refused(route, &http(status, code)), want, "{status}");
        }
        // Sent, and no answer to go by: a change may have been made.
        for route in [Route::Password, Route::Confirm, Route::TotpConfirm] {
            for lost in [TransportError::Closed, http(500, None)] {
                assert_eq!(refused(route, &lost), AccountError::Unconfirmed);
            }
            assert_eq!(
                refused(route, &TransportError::Connect),
                AccountError::Failed
            );
        }
        assert_eq!(
            refused(Route::Read, &TransportError::Closed),
            AccountError::Failed
        );
    }

    #[test]
    fn a_warning_means_the_other_devices_stay() {
        assert!(!changed(b"").others_stay);
        assert!(!changed(b"junk").others_stay);
        assert!(changed(br#"{"warning":"sign them out by hand"}"#).others_stay);
    }
}
