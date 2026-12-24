//! Message search, the account calls of Settings and My uploads.

use owncord_client::{SignInStep, sign_in};
use secrecy::ExposeSecret;
use serde_json::json;

use crate::harness::raw::RawClient;
use crate::harness::{Device, PASSWORD, Server, password_sign_in, totp, totp_step};
use crate::media::silent_wav;

/// Message search against the real server: words and a `from:` filter find
/// the sent messages (the reply shape decodes), and a filter-only search
/// pages newest first with the server's cursor.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn message_search() {
    use owncord_client::types::{SearchRequest, SearchSort};

    let server = Server::start().await;
    let seeded = server.seed().await;
    let general = seeded.general;
    let ta = server.transport(server.port).await;
    let mut alice = Device::new("alice");
    alice
        .connect(ta.clone(), password_sign_in(&ta, "alice").await, general)
        .await;
    for i in 0..3 {
        let text = format!("searchable kiwifruit {i}");
        alice.send(general, &text).await;
        alice.wait_delivered(general, &text).await;
    }
    let req = |q: &str| SearchRequest {
        tz: Some("Europe/Brussels".to_owned()),
        ..SearchRequest::new(q)
    };
    let (h, sid) = (alice.h(), alice.sid());

    let page = h
        .search(sid, req("kiwifru from:alice"))
        .unwrap()
        .await
        .unwrap();
    assert_eq!(page.results.len(), 3);
    assert!(page.next_before.is_none(), "relevance with words: one page");
    assert!(
        page.results
            .iter()
            .all(|r| r.channel_id == general && r.user.username == "alice")
    );

    let mut filters = req("from:alice");
    filters.limit = 2;
    let first = h.search(sid, filters.clone()).unwrap().await.unwrap();
    assert_eq!(first.results.len(), 2);
    let cursor = first.next_before.expect("a filter-only search pages");
    let next = filters.next_page(cursor);
    assert_eq!(next.sort, SearchSort::Recent);
    let second = h.search(sid, next).unwrap().await.unwrap();
    assert!(!second.results.is_empty());
    assert!(second.results.iter().all(|r| r.message_id < cursor));

    alice.assert_protocol_clean();
    alice.shutdown().await;
}

/// Every account call of Settings > Account against the real server, in the
/// order one user could make them: the reply shapes decode and the refusals
/// map to what the page shows. Ends with the account deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn account_security() {
    use owncord_client::{Account, AccountApi, AccountError, AccountHooks};

    struct NoHooks;
    impl AccountHooks for NoHooks {}

    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    let other_device = password_sign_in(&t, "alice").await;
    let token = password_sign_in(&t, "alice").await;
    let account = Account::new(t.clone(), token.clone(), std::sync::Arc::new(NoHooks));
    let new_password = "a-Different-passw0rd!";

    // Reads.
    assert!(!account.totp_enabled().await.unwrap());
    assert!(!account.recovery_kit().await.unwrap().enrolled);
    assert!(account.api_tokens().await.unwrap().is_empty());
    let devices = account.devices().await.unwrap();
    assert_eq!(devices.iter().filter(|d| d.is_current).count(), 1);
    assert!(devices.len() >= 2, "{devices:?}");

    // The pinned server cannot add a phone by a code. When this fails it can:
    // write the scenario, and take the calls off the list in `guard.rs`.
    let phones = account.phones().unwrap();
    assert!(!phones.supported().await.unwrap());

    // Password: a wrong one is refused; a change signs the others out.
    assert_eq!(
        account
            .change_password("not-the-password-1!".into(), new_password.into(), false)
            .await
            .unwrap_err(),
        AccountError::WrongPassword
    );
    let changed = account
        .change_password(PASSWORD.into(), new_password.into(), true)
        .await
        .unwrap();
    assert!(!changed.others_stay);
    assert!(
        t.get("/api/v1/auth/me", Some(&other_device), None)
            .await
            .is_err()
    );
    let devices = account.devices().await.unwrap();
    assert_eq!(devices.len(), 1);
    assert!(devices[0].is_current);

    // Recovery kit.
    let kit = account.new_recovery_kit(new_password.into()).await.unwrap();
    assert!(!kit.expose_secret().is_empty());
    assert!(account.recovery_kit().await.unwrap().enrolled);

    // Two-factor: set up, a wrong code, confirm, new codes, off.
    assert_eq!(
        account.start_totp(PASSWORD.into()).await.unwrap_err(),
        AccountError::WrongPassword
    );
    let setup = account.start_totp(new_password.into()).await.unwrap();
    assert!(!setup.backup_codes.is_empty());
    let secret = setup
        .uri
        .expose_secret()
        .split(['?', '&'])
        .find_map(|p| p.strip_prefix("secret="))
        .and_then(|s| {
            data_encoding::BASE32_NOPAD
                .decode(s.trim_end_matches('=').as_bytes())
                .ok()
        })
        .expect("a secret in the setup link");
    let code = totp(&secret, totp_step());
    let wrong = format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000);
    assert_eq!(
        account
            .confirm_totp(new_password.into(), wrong.into())
            .await
            .unwrap_err(),
        AccountError::WrongCode
    );
    account
        .confirm_totp(new_password.into(), code.into())
        .await
        .unwrap();
    assert!(account.totp_enabled().await.unwrap());
    let codes = account
        .new_recovery_codes(new_password.into())
        .await
        .unwrap();
    assert!(!codes.is_empty());
    account.disable_totp(new_password.into()).await.unwrap();
    assert!(!account.totp_enabled().await.unwrap());

    // Username: taken, then free.
    assert_eq!(
        account.change_username("bob".into()).await.unwrap_err(),
        AccountError::NameTaken
    );
    account.change_username("alicia".into()).await.unwrap();

    // One device out, then a row that is gone already.
    let step = sign_in(t.clone(), "alicia".into(), new_password.into())
        .await
        .unwrap();
    assert!(matches!(step, SignInStep::SignedIn(_)), "{step:?}");
    let devices = account.devices().await.unwrap();
    let other = devices.iter().find(|d| !d.is_current).unwrap().id;
    account.sign_out_device(other).await.unwrap();
    assert_eq!(account.devices().await.unwrap().len(), 1);
    assert_eq!(
        account.sign_out_device(other).await.unwrap_err(),
        AccountError::NotFound
    );
    assert_eq!(
        account.revoke_api_token(1).await.unwrap_err(),
        AccountError::NotFound
    );

    // Delete: a wrong password is refused; after it the sign-in is gone.
    assert_eq!(
        account.delete(PASSWORD.into()).await.unwrap_err(),
        AccountError::WrongPassword
    );
    account.delete(new_password.into()).await.unwrap();
    assert!(t.get("/api/v1/auth/me", Some(&token), None).await.is_err());

    // Signing out everywhere takes this device too.
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "bob").await;
    let account = Account::new(t, token, std::sync::Arc::new(NoHooks));
    assert!(account.sign_out_everywhere().await.unwrap());
}

/// The calls of Settings > My uploads against the real server: the reply
/// shapes decode, every query is accepted, an uploaded file is listed and can
/// be removed, and a file that is not there reads as gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn my_uploads() {
    use owncord_client::my_uploads::{
        MyUploads, UploadQuery, UploadSort, UploadsApi, UploadsError,
    };

    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let files = MyUploads::new(t.clone(), token);

    assert_eq!(files.usage().await.unwrap().used_bytes, 0);
    for sort in [UploadSort::Newest, UploadSort::Largest] {
        for name in ["", "a&b=c #é"] {
            let query = UploadQuery {
                sort,
                name: name.into(),
                cursor: None,
            };
            let page = files.list(query).await.unwrap();
            assert!(page.items.is_empty());
            assert_eq!(page.next_cursor, None);
        }
    }
    let bytes = silent_wav();
    let mut alice = RawClient::connect(&t, "alice").await;
    let id = alice.upload("tone.wav", "audio/wav", &bytes).await;
    let general = seeded.general.get();
    alice
        .say(general, "listen", json!({"attachments": [id.clone()]}))
        .await;
    let size = u64::try_from(bytes.len()).unwrap();
    assert_eq!(files.usage().await.unwrap().used_bytes, size);
    let query = UploadQuery {
        sort: UploadSort::Largest,
        name: "TONE".into(),
        cursor: None,
    };
    let page = files.list(query.clone()).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let row = &page.items[0];
    assert_eq!(&*row.attachment.filename, "tone.wav");
    assert_eq!(row.channel_id, Some(seeded.general));
    assert!(row.removable);
    files.remove(id).await.unwrap();
    assert!(files.list(query).await.unwrap().items.is_empty());
    assert_eq!(files.usage().await.unwrap().used_bytes, 0);

    assert_eq!(
        files
            .remove("00000000-0000-4000-8000-000000000000".into())
            .await
            .unwrap_err(),
        UploadsError::Gone
    );
}
