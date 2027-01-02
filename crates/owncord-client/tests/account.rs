//! The account's security calls over a local HTTP server: what each sends,
//! and what the app is told after a change.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use std::sync::{Arc, Mutex};

use owncord_client::account::BoxFuture;
use owncord_client::{Account, AccountApi, AccountError, AccountHooks};
use owncord_proto::payloads::SignedInDevice;
use owncord_transport::{AddrPolicy, PinStore, RestCalls, ServerAddr, Transport, TransportOptions};
use secrecy::{ExposeSecret, SecretString};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Answers each request with the next canned reply (status 0: hangs up
/// instead) and keeps what it got:
/// `"METHOD path body"`, with the bearer checked.
async fn serve(replies: Vec<(u16, &'static str)>) -> (Arc<Transport>, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(async move {
        for (status, body) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = [0u8; 2048];
            let (head, sent) = loop {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "the client closed early");
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                let Some((head, rest)) = text.split_once("\r\n\r\n") else {
                    continue;
                };
                let length = head
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")?
                            .parse()
                            .ok()
                    })
                    .unwrap_or(0usize);
                if rest.len() >= length {
                    break (head.to_owned(), rest.to_owned());
                }
            };
            assert!(
                head.to_lowercase()
                    .contains("authorization: bearer token-1"),
                "{head}"
            );
            let line = head.lines().next().unwrap();
            let line = line.trim_end_matches(" HTTP/1.1");
            log.lock()
                .unwrap()
                .push(format!("{line} {sent}").trim_end().to_owned());
            if status == 0 {
                // The answer never arrives.
                continue;
            }
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let addr = ServerAddr::parse(&format!("http://127.0.0.1:{port}"), policy).unwrap();
    let transport = Transport::new(
        addr,
        Arc::new(PinStore::new(None)),
        TransportOptions::default(),
    )
    .unwrap();
    (Arc::new(transport), seen)
}

#[derive(Default)]
struct Hooks(Mutex<Vec<String>>);

impl Hooks {
    fn note(&self, what: String) -> BoxFuture<'_, ()> {
        self.0.lock().unwrap().push(what);
        Box::pin(async {})
    }
}

impl AccountHooks for Hooks {
    fn password_changed(&self, new: &SecretString) -> BoxFuture<'_, ()> {
        self.note(format!("password {}", new.expose_secret()))
    }
    fn username_changed(&self, name: &str) -> BoxFuture<'_, ()> {
        self.note(format!("username {name}"))
    }
    fn signed_out(&self) -> BoxFuture<'_, ()> {
        self.note("signed out".into())
    }
    fn deleted(&self) -> BoxFuture<'_, ()> {
        self.note("deleted".into())
    }
}

struct Rig {
    account: Account,
    hooks: Arc<Hooks>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    async fn new(replies: Vec<(u16, &'static str)>) -> Self {
        let (transport, seen) = serve(replies).await;
        let hooks = Arc::new(Hooks::default());
        let account = Account::new(RestCalls::new(transport, secret("token-1")), hooks.clone());
        Self {
            account,
            hooks,
            seen,
        }
    }
    fn hooks(&self) -> Vec<String> {
        self.hooks.0.lock().unwrap().clone()
    }
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

fn secret(s: &str) -> SecretString {
    SecretString::from(s.to_owned())
}

#[tokio::test]
async fn a_password_change_tells_the_app_and_says_when_others_stay() {
    let rig = Rig::new(vec![
        (204, ""),
        (200, r#"{"warning":"by hand"}"#),
        (403, r#"{"error":"FORBIDDEN","message":"x"}"#),
    ])
    .await;
    let change = |new: &str| {
        rig.account
            .change_password(secret("old"), secret(new), true)
    };
    assert!(!change("new-1").await.unwrap().others_stay);
    assert!(change("new-2").await.unwrap().others_stay);
    assert_eq!(
        change("new-3").await.unwrap_err(),
        AccountError::WrongPassword
    );
    // The refused change told the app nothing.
    assert_eq!(rig.hooks(), ["password new-1", "password new-2"]);
    assert_eq!(
        rig.seen()[0],
        r#"PUT /api/v1/users/me/password {"old_password":"old","new_password":"new-1","revoke_api_tokens":true}"#
    );
}

#[tokio::test]
async fn two_factor_goes_on_off_and_makes_new_codes() {
    let rig = Rig::new(vec![
        (200, r#"{"qr_uri":"otpauth://x","backup_codes":["a","b"]}"#),
        (401, r#"{"error":"UNAUTHORIZED","message":"x"}"#),
        (204, ""),
        (200, r#"{"backup_codes":["c"]}"#),
        (204, ""),
        (200, r#"{"id":1,"username":"ann","totp_enabled":true}"#),
    ])
    .await;
    let setup = rig.account.start_totp(secret("pw")).await.unwrap();
    assert_eq!(setup.uri.expose_secret(), "otpauth://x");
    assert_eq!(setup.backup_codes.len(), 2);
    let confirm = |code: &str| rig.account.confirm_totp(secret("pw"), secret(code));
    assert_eq!(
        confirm("000000").await.unwrap_err(),
        AccountError::WrongCode
    );
    assert!(confirm("123456").await.is_ok());
    let codes = rig.account.new_recovery_codes(secret("pw")).await.unwrap();
    assert_eq!(codes[0].expose_secret(), "c");
    assert!(rig.account.disable_totp(secret("pw")).await.is_ok());
    assert!(rig.account.totp_enabled().await.unwrap());
    assert_eq!(
        rig.seen(),
        [
            r#"POST /api/v1/users/me/totp/enable {"password":"pw"}"#,
            r#"POST /api/v1/users/me/totp/confirm {"password":"pw","code":"000000"}"#,
            r#"POST /api/v1/users/me/totp/confirm {"password":"pw","code":"123456"}"#,
            r#"POST /api/v1/users/me/totp/recovery-codes {"password":"pw"}"#,
            r#"DELETE /api/v1/users/me/totp {"password":"pw"}"#,
            "GET /api/v1/auth/me",
        ]
    );
}

#[tokio::test]
async fn the_recovery_kit_reads_and_shows_its_secret_once() {
    let rig = Rig::new(vec![
        (
            200,
            r#"{"enrolled":false,"used_at":"2026-07-01T10:00:00Z"}"#,
        ),
        (200, r#"{"kit_secret":"KIT","created_at":"now"}"#),
        (200, r#"{"created_at":"now"}"#),
    ])
    .await;
    let status = rig.account.recovery_kit().await.unwrap();
    assert!(!status.enrolled && status.used_at.is_some());
    let kit = rig.account.new_recovery_kit(secret("pw")).await.unwrap();
    assert_eq!(kit.expose_secret(), "KIT");
    // A reply without the secret is not an empty kit, and the server may
    // have made one.
    assert_eq!(
        rig.account
            .new_recovery_kit(secret("pw"))
            .await
            .unwrap_err(),
        AccountError::Unconfirmed
    );
}

/// A proxy's own page instead of the server's answer.
#[tokio::test]
async fn an_answer_that_is_no_answer_fails_a_read_and_leaves_a_change_open() {
    let page = (200, "<html>Please wait</html>");
    let rig = Rig::new(vec![page; 3]).await;
    let read = rig.account.totp_enabled().await;
    assert_eq!(read.unwrap_err(), AccountError::Failed);
    let started = rig.account.start_totp(secret("pw")).await;
    assert_eq!(started.unwrap_err(), AccountError::Failed);
    let codes = rig.account.new_recovery_codes(secret("pw")).await;
    assert_eq!(codes.unwrap_err(), AccountError::Unconfirmed);
}

#[tokio::test]
async fn devices_and_tokens_are_listed_and_ended() {
    let rig = Rig::new(vec![
        (
            200,
            r#"{"sessions":[{"id":7,"device":"x","ip":"","created_at":"a","last_used":"b","is_current":true,"unseen":false}]}"#,
        ),
        (204, ""),
        (404, r#"{"error":"NOT_FOUND","message":"x"}"#),
        (
            200,
            r#"{"tokens":[{"id":4,"label":"bot","created_at":"a","last_used":null,"expires_at":null}]}"#,
        ),
        (204, ""),
        (200, r#"{"sessions_revoked":2,"current_session_revoked":true}"#),
    ])
    .await;
    let devices: Vec<SignedInDevice> = rig.account.devices().await.unwrap();
    assert!(devices[0].is_current && devices[0].id == 7);
    assert!(rig.account.sign_out_device(9).await.is_ok());
    assert_eq!(
        rig.account.sign_out_device(9).await.unwrap_err(),
        AccountError::NotFound
    );
    let tokens = rig.account.api_tokens().await.unwrap();
    assert_eq!(
        (tokens[0].label.as_str(), &tokens[0].last_used),
        ("bot", &None)
    );
    assert!(rig.account.revoke_api_token(4).await.is_ok());
    assert!(rig.hooks().is_empty());
    assert!(rig.account.sign_out_everywhere().await.unwrap());
    assert_eq!(rig.hooks(), ["signed out"]);
    assert_eq!(rig.seen()[1], "DELETE /api/v1/users/me/sessions/9");
    assert_eq!(rig.seen()[4], "DELETE /api/v1/users/me/api-tokens/4");
    assert_eq!(rig.seen()[5], "DELETE /api/v1/users/me/sessions");
}

#[tokio::test]
async fn a_rename_and_a_deletion_tell_the_app() {
    let rig = Rig::new(vec![
        (409, r#"{"error":"CONFLICT","message":"x"}"#),
        (200, r#"{"id":1,"username":"nora"}"#),
        (400, r#"{"error":"INVALID_INPUT","message":"x"}"#),
        (204, ""),
    ])
    .await;
    let rename = |name: &str| rig.account.change_username(name.to_owned());
    assert_eq!(rename("bob").await.unwrap_err(), AccountError::NameTaken);
    rename("nora").await.unwrap();
    assert_eq!(
        rig.account.delete(secret("no")).await.unwrap_err(),
        AccountError::WrongPassword
    );
    assert_eq!(rig.hooks(), ["username nora"]);
    rig.account.delete(secret("pw")).await.unwrap();
    assert_eq!(rig.hooks(), ["username nora", "deleted"]);
    assert_eq!(
        rig.seen()[3],
        r#"DELETE /api/v1/auth/account {"password":"pw"}"#
    );
}

/// The server hung up while it erased the account: the app asks whether the
/// sign-in still counts, and only a clear no means deleted.
#[tokio::test]
async fn a_lost_deletion_answer_is_settled_by_asking() {
    let rig = Rig::new(vec![
        (0, ""),
        (200, r#"{"id":1,"username":"nora"}"#),
        (0, ""),
        (401, r#"{"error":"UNAUTHORIZED","message":"x"}"#),
        (504, "gateway timeout"),
        (401, r#"{"error":"UNAUTHORIZED","message":"x"}"#),
        (0, ""),
        (0, ""),
    ])
    .await;
    let gone = rig.account.delete(secret("pw")).await;
    assert_eq!(
        gone.unwrap_err(),
        AccountError::Unconfirmed,
        "still there, and may be on its way out"
    );
    assert!(rig.hooks().is_empty());
    rig.account.delete(secret("pw")).await.unwrap();
    assert_eq!(rig.hooks(), ["deleted"]);
    assert_eq!(rig.seen()[3], "GET /api/v1/auth/me");
    rig.account.delete(secret("pw")).await.unwrap();
    assert_eq!(rig.hooks(), ["deleted", "deleted"], "a proxy gave up");
    let unknown = rig.account.delete(secret("pw")).await;
    assert_eq!(
        unknown.unwrap_err(),
        AccountError::Unconfirmed,
        "no one to ask"
    );
}
