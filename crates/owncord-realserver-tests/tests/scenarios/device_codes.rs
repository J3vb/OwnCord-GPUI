//! Signing in with a QR code, both ways, with a phone made of plain requests
//! and with this client on both sides.
//! The server at the pinned commit cannot do it: there both ways are refused.
//! The nightly run against OwnCord's `dev` goes all the way.

use std::sync::Arc;

use owncord_client::device_codes::QrText;
use owncord_client::device_codes::add_phone::{AddPhoneError, PhoneNews, ScanError};
use owncord_client::device_codes::scan::{self, Scanned};
use owncord_client::device_codes::sign_in::PhoneStep;
use owncord_client::flow::{SignIns, Step};
use owncord_client::types::FailureKind;
use owncord_client::{Account, AccountApi, AccountHooks, ProfileStore, SignInFlow};
use owncord_transport::{AddrPolicy, PinStore, RestCalls, Transport};
use secrecy::SecretString;
use serde_json::{Value, json};

use crate::harness::{Device, PASSWORD, Server, password_sign_in, post};

const CODES: &str = "/api/v1/users/me/device-codes";

struct NoHooks;
impl AccountHooks for NoHooks {}

/// The code a phone finds in the picture.
fn scanned(text: &QrText) -> Value {
    let (_, query) = text.as_str().split_once('?').unwrap();
    let code = query.split('&').find_map(|part| part.strip_prefix("c="));
    json!({ "code": code.unwrap() })
}

/// The sign-in of a device that knows no server yet.
fn signed_out(device: &Device, profiles: &Arc<ProfileStore>) -> SignIns {
    let flow = SignInFlow::new(Arc::new(PinStore::new(None)), None, AddrPolicy::default());
    SignIns::with_steps(device.h(), Arc::new(flow), Arc::clone(profiles))
}

/// A new phone scans the code of a signed-in PC, and is signed in once the
/// number it shows was typed there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_pc_adds_a_phone() {
    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let account = Account::new(RestCalls::new(t.clone(), token), Arc::new(NoHooks));
    let phones = account.phones().unwrap();
    // The phone could not reach this server; the page says so.
    let here = format!("127.0.0.1:{}", server.port);
    assert_eq!(phones.only_here(), Some(here));

    let opened = phones.open(PASSWORD.into()).await;
    if !phones.supported().await.unwrap() {
        assert_eq!(opened.unwrap_err(), AddPhoneError::Unsupported);
        return;
    }
    let wrong = phones.open("not-the-password-1!".into()).await;
    assert_eq!(wrong.unwrap_err(), AddPhoneError::WrongPassword);

    let code = opened.unwrap();
    let claim = "/api/v1/auth/device-code/claim";
    let phone = post(&t, claim, &scanned(&code.text), None).await;
    assert_eq!(phone["username"], "alice");
    let seen = phones.news(code.id.clone(), None).await.unwrap();
    assert!(matches!(seen, PhoneNews::Scanned(_)), "{seen:?}");
    let number = phone["number"].as_str().unwrap().to_owned();
    phones.approve(code.id.clone(), number).await.unwrap();
    let approved = phones.news(code.id.clone(), Some(seen)).await.unwrap();
    assert_eq!(approved, PhoneNews::Approved);
    let secret = json!({ "secret": phone["secret"] });
    let signed_in = post(&t, "/api/v1/auth/device-code/poll", &secret, None).await;
    assert_eq!(signed_in["user"]["username"], "alice");
    let done = phones.news(code.id, Some(approved)).await.unwrap();
    assert_eq!(done, PhoneNews::SignedIn);
    let token = SecretString::from(signed_in["token"].as_str().unwrap().to_owned());
    let me = t.get("/api/v1/auth/me", Some(&token), None).await;
    me.expect("the phone has a session");

    let other = phones.open(PASSWORD.into()).await.unwrap();
    phones.cancel(other.id.clone()).await;
    let late = phones.news(other.id, None).await;
    assert_eq!(late.unwrap_err(), AddPhoneError::Over);
}

/// A signed-in phone scans the code of a PC, and the PC is signed in once
/// the number it shows was typed on the phone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn a_phone_signs_a_pc_in() {
    let server = Server::start().await;
    server.seed().await;
    let t: Arc<Transport> = server.transport(server.port).await;
    let phone = password_sign_in(&t, "alice").await;

    let pc = Device::new("pc");
    let profiles = Arc::new(ProfileStore::new(None));
    let sign_ins = signed_out(&pc, &profiles);
    let address = format!("https://127.0.0.1:{}", server.port);
    let Ok(Step::Certificate(cert)) = sign_ins.phone_code(address).await else {
        panic!("the certificate is new");
    };
    let step = (sign_ins.trust_certificate(cert.fingerprint().to_owned())).await;
    if !t.server_info().await.unwrap().qr_sign_in {
        assert_eq!(step.err().unwrap().kind, FailureKind::NoPhoneSignIn);
        pc.shutdown().await;
        return;
    }
    let Ok(Step::Phone(PhoneStep::Code { text, .. })) = step else {
        panic!("no code to scan");
    };
    let scan = format!("{CODES}/scan");
    let request = post(&t, &scan, &scanned(&text), Some(&phone)).await;
    let Ok(Step::Phone(PhoneStep::Number(shown))) = sign_ins.wait_for_phone().await else {
        panic!("no number to type");
    };
    assert_eq!(shown.username, "alice");
    let approve = format!("{CODES}/{}/approve", request["id"].as_str().unwrap());
    let number = json!({ "number": shown.number });
    post(&t, &approve, &number, Some(&phone)).await;
    let Ok(Step::Connected(..)) = sign_ins.wait_for_phone().await else {
        panic!("not signed in");
    };
    assert_eq!(profiles.list()[0].username, "alice");
    pc.shutdown().await;
}

/// This client on both sides: it signs in by a code it scanned, and it lets
/// another device in whose code it scanned.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn this_client_scans_both_codes() {
    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    if !t.server_info().await.unwrap().qr_sign_in {
        return;
    }
    let token = password_sign_in(&t, "alice").await;
    let account = Account::new(RestCalls::new(t.clone(), token), Arc::new(NoHooks));
    let phones = account.phones().unwrap();

    let shown = phones.open(PASSWORD.into()).await.unwrap();
    let Scanned::SignsIn(code) = scan::read(shown.text.as_str()) else {
        panic!("not a code that signs in");
    };
    let new = Device::new("new");
    let profiles = Arc::new(ProfileStore::new(None));
    let sign_ins = signed_out(&new, &profiles);
    let Ok(Step::Certificate(cert)) = sign_ins.scanned_code(code.clone()).await else {
        panic!("the certificate is new");
    };
    let step = (sign_ins.trust_certificate(cert.fingerprint().to_owned())).await;
    let Ok(Step::Phone(PhoneStep::Confirm { number, .. })) = step else {
        panic!("no question whose account it is");
    };
    assert_eq!(number.username, "alice");
    phones.approve(shown.id, number.number).await.unwrap();
    let Ok(Step::Connected(..)) = sign_ins.wait_for_phone().await else {
        panic!("not signed in");
    };
    assert_eq!(profiles.list()[0].username, "alice");
    let again = sign_ins.scanned_code(code).await;
    assert!(matches!(again, Ok(Step::Phone(PhoneStep::Over))));
    new.shutdown().await;

    let other = Device::new("other");
    let sign_ins = signed_out(&other, &Arc::new(ProfileStore::new(None)));
    let address = format!("https://127.0.0.1:{}", server.port);
    let Ok(Step::Certificate(cert)) = sign_ins.phone_code(address).await else {
        panic!("the certificate is new");
    };
    let step = (sign_ins.trust_certificate(cert.fingerprint().to_owned())).await;
    let Ok(Step::Phone(PhoneStep::Code { text, .. })) = step else {
        panic!("no code to scan");
    };
    let Scanned::LetsIn(code) = scan::read(text.as_str()) else {
        panic!("not a code that lets a device in");
    };
    let (id, _) = phones.scan(code.clone()).await.unwrap();
    assert_eq!(phones.scan(code).await.unwrap_err(), ScanError::Over);
    let Ok(Step::Phone(PhoneStep::Number(shown))) = sign_ins.wait_for_phone().await else {
        panic!("no number to type");
    };
    phones.approve(id, shown.number).await.unwrap();
    let Ok(Step::Connected(..)) = sign_ins.wait_for_phone().await else {
        panic!("not signed in");
    };
    other.shutdown().await;
}
