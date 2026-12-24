//! Registration, recovery and sign-in with TOTP, and canary secrets that
//! must reach neither the logs nor `Debug`.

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

mod common;

use common::{ch, connected, params, start, uid, until};
use std::future::Future;
use std::io::Write;
use std::sync::{Arc, Mutex};

use owncord_client::{
    ClientTimings, RegisterStep, Registration, SignInApi, SignInError, SignInStep, recover,
    register, sign_in,
};
use owncord_core::VisiblePanes;
use owncord_proto::payloads::{
    LoginOutcome, LoginRequest, RecoverRequest, RegisterOutcome, RegisterRequest, RestUser,
    VerifyTotpRequest,
};
use owncord_testserver::FakeServer;
use owncord_transport::TransportError;
use owncord_voice_api::{CallOwnership, test_security};
use secrecy::{ExposeSecret, SecretString};

const CANARY_PASSWORD: &str = "canary-pw-5b1f0e";

const CANARY_PARTIAL: &str = "canary-partial-9d2c41";

const CANARY_CODE: &str = "731905";

const CANARY_TOKEN: &str = "canary-token-e47a03";

const CANARY_INVITE: &str = "canary-invite-51be07";

const CANARY_KIT: &str = "canary-kit-c60f1d";

struct FakeApi;

impl SignInApi for FakeApi {
    fn login(
        &self,
        request: LoginRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.password.expose_secret() == CANARY_PASSWORD {
                Ok(LoginOutcome::NeedsTotp {
                    partial_token: SecretString::from(CANARY_PARTIAL),
                })
            } else {
                Err(TransportError::Connect.into())
            }
        })
    }

    fn verify_totp(
        &self,
        partial_token: SecretString,
        request: VerifyTotpRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if partial_token.expose_secret() == CANARY_PARTIAL
                && request.code.expose_secret() == CANARY_CODE
            {
                Ok(LoginOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                    recovery_codes_remaining: None,
                })
            } else {
                Err(TransportError::Connect.into())
            }
        })
    }

    fn register(
        &self,
        request: RegisterRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<RegisterOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.invite_code.expose_secret() == CANARY_INVITE {
                Ok(RegisterOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                })
            } else {
                Ok(RegisterOutcome::PendingApproval)
            }
        })
    }

    fn current_user(
        &self,
        _token: SecretString,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<RestUser, SignInError>> + Send + '_>> {
        Box::pin(async { Err(TransportError::Connect.into()) })
    }

    fn recover(
        &self,
        request: RecoverRequest,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<LoginOutcome, SignInError>> + Send + '_>>
    {
        Box::pin(async move {
            if request.kit_secret.expose_secret() == CANARY_KIT {
                Ok(LoginOutcome::SignedIn {
                    token: SecretString::from(CANARY_TOKEN),
                    user: None,
                    recovery_codes_remaining: None,
                })
            } else {
                // Never a real answer: a recovery skips the second factor.
                Ok(LoginOutcome::NeedsTotp {
                    partial_token: SecretString::from(CANARY_PARTIAL),
                })
            }
        })
    }
}

/// Registration and recovery: a session or a wait for approval, a recovery
/// answer that asks for a code is refused, and no secret shows in `Debug`.
#[tokio::test]
async fn registration_and_recovery_steps() {
    let api: Arc<dyn SignInApi> = Arc::new(FakeApi);
    let registration = |invite: Option<&str>| Registration {
        username: "me".to_owned(),
        password: SecretString::from(CANARY_PASSWORD),
        invite: invite.map(SecretString::from),
    };
    let mut debug = format!("{:?}", registration(Some(CANARY_INVITE)));
    let step = register(Arc::clone(&api), registration(Some(CANARY_INVITE)))
        .await
        .unwrap();
    debug.push_str(&format!("{step:?}"));
    let RegisterStep::SignedIn(signed) = step else {
        panic!("signed in expected")
    };
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);
    assert!(matches!(
        register(Arc::clone(&api), registration(None))
            .await
            .unwrap(),
        RegisterStep::PendingApproval
    ));

    let recover_with = |secret: &'static str| {
        recover(
            Arc::clone(&api),
            "me".to_owned(),
            SecretString::from(secret),
            SecretString::from(CANARY_PASSWORD),
        )
    };
    let signed = recover_with(CANARY_KIT).await.unwrap();
    debug.push_str(&format!("{signed:?}"));
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);
    let err = recover_with("other").await.unwrap_err();
    debug.push_str(&format!("{err:?}"));
    assert!(matches!(err.error, TransportError::Decode(_)), "{err:?}");
    assert!(!debug.contains("canary"), "{debug}");
}

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Canary secrets: password, partial token, TOTP code, session token, voice
/// token and voice identity key pass through sign-in (with a wrong code first), connect,
/// send and a voice join; none appears in any log line or `Debug` output.
#[tokio::test(start_paused = true)]
async fn canary_secrets_never_reach_logs_or_debug() {
    let captured = Captured::default();
    let sink = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let mut debug = String::new();

    let api: Arc<dyn SignInApi> = Arc::new(FakeApi);
    let step = sign_in(
        Arc::clone(&api),
        "me".to_owned(),
        SecretString::from(CANARY_PASSWORD),
    )
    .await
    .unwrap();
    debug.push_str(&format!("{step:?}"));
    let SignInStep::NeedsTotp(challenge) = step else {
        panic!("TOTP expected")
    };
    let (challenge, err) = challenge
        .verify(SecretString::from("000000"))
        .await
        .unwrap_err();
    debug.push_str(&format!("{challenge:?} {err:?}"));
    let step = challenge
        .verify(SecretString::from(CANARY_CODE))
        .await
        .unwrap();
    debug.push_str(&format!("{step:?}"));
    let SignInStep::SignedIn(signed) = step else {
        panic!("signed in expected")
    };
    assert_eq!(signed.token.expose_secret(), CANARY_TOKEN);

    let server = FakeServer::new();
    server.add_account(CANARY_TOKEN, 7, "me");
    let (client, engine) = start(ClientTimings::default());
    let h = client.handle();
    let mut p = params(&server, CANARY_TOKEN);
    p.token = signed.token;
    p.profile = "fake/canary".to_owned();
    debug.push_str(&format!("{p:?}"));
    let sid = h.connect(p).await.unwrap();
    connected(&h, sid).await;
    h.navigate(VisiblePanes {
        session_id: Some(sid),
        main_channel: Some(ch(1)),
        ..VisiblePanes::default()
    });
    let ticket = h.send_message(sid, ch(1), "hello".to_owned()).unwrap();
    let _ = ticket.result.await;
    let security = test_security(uid(7));
    let pkcs8 = security.identity.expose_pkcs8().to_vec();
    debug.push_str(&format!("{security:?}"));
    h.set_voice_security(sid, security).unwrap();
    h.join_voice(sid, ch(10)).unwrap();
    until("held", || {
        matches!(h.ownership(sid), CallOwnership::HeldHere(_))
    })
    .await;
    debug.push_str(&format!("{:?}", engine.directives()));
    debug.push_str(&format!("{:?}", h.deltas().take_all()));
    debug.push_str(&format!("{:?} {h:?} {client:?}", h.session(sid).unwrap()));
    h.shutdown().await;

    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    for secret in [
        CANARY_PASSWORD,
        CANARY_PARTIAL,
        CANARY_CODE,
        CANARY_TOKEN,
        "lk-token",
    ] {
        assert!(!logs.contains(secret), "a secret reached the logs");
        assert!(!debug.contains(secret), "a secret reached Debug output");
    }
    // The identity key: its private scalar follows the first `04 20` (OCTET
    // STRING, 32 bytes) of the PKCS#8 document; look for it as decimal
    // bytes (`{:?}` of a slice) and as hex.
    let at = pkcs8.windows(2).position(|w| w == [4, 32]).unwrap() + 2;
    let scalar = &pkcs8[at..at + 32];
    let decimal = format!("{:?}", &scalar[..8]);
    let decimal = decimal.trim_matches(['[', ']']);
    let hex: String = scalar[..8].iter().map(|b| format!("{b:02x}")).collect();
    for text in [&logs, &debug] {
        assert!(!text.contains(decimal), "the identity key leaked");
        assert!(
            !text.to_lowercase().contains(&hex),
            "the identity key leaked"
        );
    }
    assert!(!debug.is_empty());
}
