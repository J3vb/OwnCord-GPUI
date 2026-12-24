//! The account calls without a server.

use std::future::poll_fn;
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use owncord_client::account::{
    AccountApi, AccountError, AccountResult, ApiToken, BoxFuture, Changed, RecoveryKitStatus,
    SignedInDevice, TotpSetup,
};
use owncord_client::device_codes::add_phone::AddPhoneApi;
use owncord_client::types::{ExposeSecret as _, SecretString};

use super::fake_phones::FakePhones;

#[derive(Default)]
struct State {
    calls: Vec<String>,
    two_factor: bool,
    kit: bool,
    devices: Vec<SignedInDevice>,
    tokens: Vec<ApiToken>,
    fail: Option<AccountError>,
    others_stay: bool,
    phones: Option<Arc<FakePhones>>,
    held: bool,
    listings: usize,
    wakers: Vec<Waker>,
}

/// Records what changed and answers from what it was told.
#[derive(Default)]
pub struct FakeAccount(Mutex<State>);

fn secret(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

impl FakeAccount {
    pub fn two_factor(&self, on: bool) {
        self.0.lock().unwrap().two_factor = on;
    }

    pub fn device(&self, id: i64, agent: &str, is_current: bool) {
        self.0.lock().unwrap().devices.push(SignedInDevice {
            id,
            device: agent.to_owned(),
            ip: "203.0.113.7".to_owned(),
            created_at: "2026-12-19T10:00:00Z".to_owned(),
            last_used: "2026-12-19 10:00:00".to_owned(),
            is_current,
            unseen: false,
        });
    }

    /// The server can sign a phone in, as `phones` says.
    pub fn phones(&self, phones: &Arc<FakePhones>) {
        self.0.lock().unwrap().phones = Some(Arc::clone(phones));
    }

    pub fn token(&self, id: i64, label: &str) {
        self.0.lock().unwrap().tokens.push(ApiToken {
            id,
            label: label.to_owned(),
            created_at: "2026-12-19T10:00:00Z".to_owned(),
            last_used: None,
        });
    }

    /// The next listing carries the mark of a new sign-in on `id`; only
    /// that one, as on the server.
    pub fn unseen(&self, id: i64) {
        let mut s = self.0.lock().unwrap();
        s.devices
            .iter_mut()
            .filter(|d| d.id == id)
            .for_each(|d| d.unseen = true);
    }

    pub fn listings(&self) -> usize {
        self.0.lock().unwrap().listings
    }

    /// The next change is refused with `e`.
    pub fn fail(&self, e: AccountError) {
        self.0.lock().unwrap().fail = Some(e);
    }

    pub fn others_stay(&self) {
        self.0.lock().unwrap().others_stay = true;
    }

    /// Changes and listings wait for [`Self::release`].
    pub fn hold(&self) {
        self.0.lock().unwrap().held = true;
    }

    pub fn release(&self) {
        let mut s = self.0.lock().unwrap();
        s.held = false;
        s.wakers.drain(..).for_each(Waker::wake);
    }

    /// The changes asked for, oldest first.
    pub fn calls(&self) -> Vec<String> {
        self.0.lock().unwrap().calls.clone()
    }

    async fn released(&self) {
        poll_fn(|cx| {
            let mut s = self.0.lock().unwrap();
            if s.held {
                s.wakers.push(cx.waker().clone());
                return Poll::Pending;
            }
            Poll::Ready(())
        })
        .await;
    }

    fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&State) -> T,
    ) -> BoxFuture<'_, AccountResult<T>> {
        let v = f(&self.0.lock().unwrap());
        Box::pin(async move { Ok(v) })
    }

    /// A change: recorded at once, made when it is released.
    fn change<T: Send + 'static>(
        &self,
        call: String,
        f: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> BoxFuture<'_, AccountResult<T>> {
        self.0.lock().unwrap().calls.push(call);
        Box::pin(async move {
            self.released().await;
            let mut s = self.0.lock().unwrap();
            match s.fail.take() {
                Some(e) => Err(e),
                None => Ok(f(&mut s)),
            }
        })
    }
}

impl AccountApi for FakeAccount {
    fn phones(&self) -> Option<Arc<dyn AddPhoneApi>> {
        let phones = self.0.lock().unwrap().phones.clone()?;
        Some(phones as Arc<dyn AddPhoneApi>)
    }
    fn totp_enabled(&self) -> BoxFuture<'_, AccountResult<bool>> {
        self.read(|s| s.two_factor)
    }
    fn change_password(
        &self,
        old: SecretString,
        new: SecretString,
        revoke_api_tokens: bool,
    ) -> BoxFuture<'_, AccountResult<Changed>> {
        let (old, new) = (old.expose_secret(), new.expose_secret());
        let call = format!("password {old} {new} {revoke_api_tokens}");
        self.change(call, |s| Changed {
            others_stay: s.others_stay,
        })
    }
    fn start_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<TotpSetup>> {
        let call = format!("start {}", password.expose_secret());
        self.change(call, |_| TotpSetup {
            uri: secret("otpauth://totp/OwnCord:owl?secret=JBSWY3DPEHPK3PXP&issuer=OwnCord"),
            backup_codes: vec![secret("AAAA-1111"), secret("BBBB-2222")],
        })
    }
    fn confirm_totp(
        &self,
        password: SecretString,
        code: SecretString,
    ) -> BoxFuture<'_, AccountResult<Changed>> {
        let (password, code) = (password.expose_secret(), code.expose_secret());
        self.change(format!("confirm {password} {code}"), |s| {
            s.two_factor = true;
            Changed { others_stay: false }
        })
    }
    fn disable_totp(&self, password: SecretString) -> BoxFuture<'_, AccountResult<Changed>> {
        self.change(format!("disable {}", password.expose_secret()), |s| {
            s.two_factor = false;
            Changed { others_stay: false }
        })
    }
    fn new_recovery_codes(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<Vec<SecretString>>> {
        self.change(format!("codes {}", password.expose_secret()), |_| {
            vec![secret("CCCC-3333")]
        })
    }
    fn recovery_kit(&self) -> BoxFuture<'_, AccountResult<RecoveryKitStatus>> {
        self.read(|s| RecoveryKitStatus {
            enrolled: s.kit,
            used_at: None,
        })
    }
    fn new_recovery_kit(
        &self,
        password: SecretString,
    ) -> BoxFuture<'_, AccountResult<SecretString>> {
        self.change(format!("kit {}", password.expose_secret()), |s| {
            s.kit = true;
            secret("kit-secret")
        })
    }
    fn devices(&self) -> BoxFuture<'_, AccountResult<Vec<SignedInDevice>>> {
        let mut s = self.0.lock().unwrap();
        s.listings += 1;
        let answer = s.devices.clone();
        s.devices.iter_mut().for_each(|d| d.unseen = false);
        let late = s.held;
        drop(s);
        Box::pin(async move {
            if late {
                self.released().await;
            }
            Ok(answer)
        })
    }
    fn sign_out_device(&self, id: i64) -> BoxFuture<'_, AccountResult<()>> {
        self.change(format!("end {id}"), move |s| {
            s.devices.retain(|d| d.id != id);
        })
    }
    fn sign_out_everywhere(&self) -> BoxFuture<'_, AccountResult<bool>> {
        self.change("end all".to_owned(), |_| true)
    }
    fn api_tokens(&self) -> BoxFuture<'_, AccountResult<Vec<ApiToken>>> {
        self.read(|s| s.tokens.clone())
    }
    fn revoke_api_token(&self, id: i64) -> BoxFuture<'_, AccountResult<()>> {
        self.change(format!("revoke {id}"), move |s| {
            s.tokens.retain(|t| t.id != id);
        })
    }
    fn change_username(&self, name: String) -> BoxFuture<'_, AccountResult<()>> {
        self.change(format!("name {name}"), |_| ())
    }
    fn delete(&self, password: SecretString) -> BoxFuture<'_, AccountResult<()>> {
        self.change(format!("delete {}", password.expose_secret()), |_| ())
    }
}
