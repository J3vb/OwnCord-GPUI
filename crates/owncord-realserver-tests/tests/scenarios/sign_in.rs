//! Signing in, a new account and its recovery, and TOTP.

use owncord_client::{
    KeptSession, RegisterStep, Registration, SignInError, SignInStep, check_kept_session, recover,
    register, sign_in,
};
use owncord_core::WindowKey;
use owncord_proto::RestErrorCode;
use owncord_proto::payloads::RegistrationMode;
use owncord_transport::TransportError;
use secrecy::SecretString;

use crate::harness::{Device, PASSWORD, Server, post, totp, totp_step, until};

/// Sign-in with a password, the TLS pin flow, and a connected session whose
/// `ready` carries the seeded channels. A wrong password is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn login() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;

    let wrong = sign_in(t.clone(), "alice".into(), "not-the-password-1!".into()).await;
    assert!(
        matches!(
            wrong,
            Err(SignInError {
                error: TransportError::Http { status: 401, .. },
                ..
            })
        ),
        "{wrong:?}"
    );

    let step = sign_in(t.clone(), "alice".into(), PASSWORD.into())
        .await
        .unwrap();
    let SignInStep::SignedIn(signed) = step else {
        panic!("alice has no TOTP: {step:?}");
    };
    assert_eq!(signed.user.as_ref().unwrap().username, "alice");

    let mut alice = Device::new("alice");
    alice.connect(t, signed.token, seeded.general).await;
    let mut names = Vec::new();
    until("channel tree", || {
        alice.pump();
        names = alice
            .view
            .channels
            .iter()
            .map(|c| (c.id, c.name.to_string()))
            .collect();
        names.iter().any(|(id, _)| *id == seeded.general)
            && names.iter().any(|(id, _)| *id == seeded.voice)
    })
    .await;
    until("general window", || {
        alice.pump();
        alice.view.windows.contains_key(&WindowKey(seeded.general))
    })
    .await;
    alice.assert_protocol_clean();
    alice.shutdown().await;
}

/// A new account: what the server says about itself first, a refused invite,
/// then an account by invite, which recovers with its recovery kit: the new
/// password signs in, the old one and the spent kit do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn register_then_recover() {
    const NEW_PASSWORD: &str = "Another-Passw0rd-42!";
    let server = Server::start().await;
    let t = server.transport(server.port).await;
    let (_owner, invite) = server.set_up_owner(&t).await;

    let info = t.server_info().await.unwrap();
    assert_eq!(info.protocol_epoch, Some(owncord_proto::PROTOCOL_EPOCH));
    assert_eq!(info.registration_mode, RegistrationMode::Invite);

    let registration = |code: &str| Registration {
        username: "nora".to_owned(),
        password: PASSWORD.into(),
        invite: Some(code.into()),
    };
    let refused = register(t.clone(), registration("not-an-invite"))
        .await
        .unwrap_err();
    assert!(
        matches!(
            refused.error,
            TransportError::Http {
                status: 400,
                api_code: Some(RestErrorCode::InvalidCredentials)
            }
        ),
        "{refused:?}"
    );
    assert!(!refused.refusal.message.is_empty());
    let step = register(t.clone(), registration(&invite)).await.unwrap();
    let RegisterStep::SignedIn(nora) = step else {
        panic!("an invite signs in at once: {step:?}");
    };
    assert_eq!(nora.user.as_ref().unwrap().username, "nora");

    let issued = post(
        &t,
        "/api/v1/users/me/recovery-kit",
        &serde_json::json!({ "password": PASSWORD }),
        Some(&nora.token),
    )
    .await;
    let kit = issued["kit_secret"].as_str().unwrap().to_owned();
    let recover_with_kit = || {
        recover(
            t.clone(),
            "nora".into(),
            kit.clone().into(),
            NEW_PASSWORD.into(),
        )
    };
    let back = recover_with_kit().await.unwrap();
    assert_eq!(
        back.user.as_ref().unwrap().id,
        nora.user.as_ref().unwrap().id
    );
    // A recovery ends every session from before it.
    let id = back.user.as_ref().unwrap().id;
    let ended = check_kept_session(&*t, nora.token, id).await.unwrap();
    assert!(matches!(ended, KeptSession::Ended), "{ended:?}");
    let live = check_kept_session(&*t, back.token, id).await.unwrap();
    assert!(matches!(live, KeptSession::Live(_)), "{live:?}");
    let spent = recover_with_kit().await.unwrap_err();
    assert!(
        matches!(spent.error, TransportError::Http { status: 401, .. }),
        "{spent:?}"
    );
    let old = sign_in(t.clone(), "nora".into(), PASSWORD.into())
        .await
        .unwrap_err();
    assert!(
        matches!(old.error, TransportError::Http { status: 401, .. }),
        "{old:?}"
    );
    let step = sign_in(t, "nora".into(), NEW_PASSWORD.into())
        .await
        .unwrap();
    assert!(matches!(step, SignInStep::SignedIn(_)), "{step:?}");
}

/// Sign-in with TOTP: the password step asks for a code; a wrong code and
/// the code already used to confirm the enrolment are refused and keep the
/// challenge usable; a fresh code from the seeded secret signs in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn login_with_totp() {
    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;

    let step = sign_in(t.clone(), "carol".into(), PASSWORD.into())
        .await
        .unwrap();
    let SignInStep::NeedsTotp(challenge) = step else {
        panic!("carol has TOTP: {step:?}");
    };
    let used = totp(&seeded.totp_secret, seeded.totp_used_step);
    let wrong = format!("{:06}", (used.parse::<u32>().unwrap() + 1) % 1_000_000);
    let (challenge, err) = challenge
        .verify(SecretString::from(wrong))
        .await
        .expect_err("a wrong code is refused");
    assert!(
        matches!(err.error, TransportError::Http { status: 401, .. }),
        "{err:?}"
    );
    let (challenge, err) = challenge
        .verify(SecretString::from(used))
        .await
        .expect_err("a used code is refused");
    assert!(matches!(err.error, TransportError::Http { .. }), "{err:?}");
    // The server accepts one step of skew either way; a step after the one
    // used at enrolment gives a code not used before.
    let fresh = totp(
        &seeded.totp_secret,
        totp_step().max(seeded.totp_used_step + 1),
    );
    let step = challenge
        .verify(SecretString::from(fresh))
        .await
        .map_err(|(_, e)| e)
        .unwrap();
    let SignInStep::SignedIn(signed) = step else {
        panic!("signed in after the code: {step:?}");
    };
    assert_eq!(signed.user.as_ref().unwrap().username, "carol");

    let mut carol = Device::new("carol");
    carol.connect(t, signed.token, seeded.general).await;
    carol.assert_protocol_clean();
    carol.shutdown().await;
}
