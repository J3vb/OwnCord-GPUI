//! What an earlier run of the app left behind, for measuring the start that
//! comes after it (`examples/measure.rs`).

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use owncord_platform::{Keychain, KeyringBackend};
use owncord_proto::UserId;
use owncord_proto::payloads::RestUser;
use owncord_voice_api::{FakeVoiceEngine, output_channel};
use secrecy::SecretString;

use super::{SignInFlow, SignInSteps};
use crate::signin::SignedIn;
use crate::types::{Delta, DeltaKind};
use crate::{Client, ClientHandle, ClientTimings, PersistRoot, Persistence};

/// How long the server gets for its first lists.
const PATIENCE: Duration = Duration::from_secs(10);

/// Who signed in where.
pub struct EarlierRun {
    /// The server's address.
    pub address: String,
    /// The certificate it shows; trusted without a question.
    pub fingerprint: String,
    /// What the server knows the account by.
    pub token: SecretString,
    /// The account.
    pub user: UserId,
    /// Its name.
    pub username: String,
}

impl EarlierRun {
    /// Signs in with Remember and Auto connect, waits for what the server
    /// sends first, and quits as the app does. `root` then holds the saved
    /// server, its pin and the account's kept lists. Returns the sign-in flow
    /// for the next run: its keychain is in memory and holds the token.
    ///
    /// # Errors
    ///
    /// What did not work, in words.
    pub async fn leave_in(self, root: &PersistRoot) -> Result<Arc<dyn SignInSteps>, String> {
        let persistence = Persistence::open(root);
        let (outputs, engine_says) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(outputs));
        let client = Client::start(engine, engine_says, ClientTimings::default(), || {})
            .map_err(|e| e.to_string())?;
        let handle = client.handle();
        let backend = KeyringBackend::in_memory().map_err(|e| e.to_string())?;
        let flow = SignInFlow::over(
            Arc::clone(&persistence.pins),
            persistence.disk().map(|(paths, _)| paths.clone()),
            Some(Keychain::new(Arc::new(backend))),
        )
        .await;
        let target = flow.target(&self.address).map_err(|e| e.to_string())?;
        persistence.pins.vouch(target.key(), &self.fingerprint);
        let signed = SignedIn {
            token: self.token,
            user: Some(RestUser {
                id: self.user,
                username: self.username.clone(),
                display_name: None,
                avatar: None,
                totp_enabled: false,
            }),
            recovery_codes_remaining: None,
            kept: false,
            unasked: false,
        };
        flow.connect(&handle, &target, signed, true)
            .await
            .map_err(|retry| retry.error.to_string())?;
        tokio::time::timeout(PATIENCE, channels_there(&handle))
            .await
            .map_err(|_| "the server sent no channels")?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let (key, user) = (target.key().as_str(), Some(self.user));
        let profiles = &persistence.profiles;
        profiles
            .remember(key, &self.address, &self.username, user, now)
            .and_then(|_| profiles.set_login(key, user, true))
            .map_err(|e| e.to_string())?;
        handle.shutdown().await;
        persistence.stop().await;
        Ok(Arc::new(flow))
    }
}

/// Waits for the server's channels: the session keeps its lists from then on.
async fn channels_there(client: &ClientHandle) {
    let there = |d: &Delta| matches!(&d.kind, DeltaKind::ChannelTreeChanged { channels } if !channels.is_empty());
    let deltas = client.deltas();
    while !deltas.take_all().iter().flat_map(|g| &g.deltas).any(there) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use owncord_testserver::{FakeServer, TlsFake};

    use super::*;
    use crate::test_support::Scratch;
    use crate::warm::WarmFile;

    /// The next start has all it needs before its server answers.
    #[tokio::test]
    async fn the_next_run_finds_the_server_its_token_and_its_lists() {
        let dir = Scratch::new();
        let root = PersistRoot::At(dir.path().to_path_buf());
        let server = FakeServer::new();
        server.add_account("token", 7, "me");
        let server = TlsFake::start(server).await.unwrap();
        let user = UserId::new(7).unwrap();
        let earlier = EarlierRun {
            address: server.addr().to_string(),
            fingerprint: server.fingerprint(),
            token: SecretString::from("token"),
            user,
            username: "me".to_owned(),
        };
        let flow = earlier.leave_in(&root).await.unwrap();

        let next = Persistence::open(&root);
        let saved = next.profiles.auto_logins();
        assert_eq!(saved.len(), 1);
        let target = flow.target(&saved[0].address).unwrap();
        assert!(next.pins.pin(target.key()).is_some());
        let kept = flow.unasked_session(&target, user, "me".to_owned()).await;
        assert!(kept.is_some());
        let (paths, _) = next.disk().unwrap();
        let (lists, _) = WarmFile::for_account(paths, &saved[0].key, user).unwrap();
        assert!(lists.load().is_some());
        next.stop().await;
    }
}
