//! The voice identity key of a live session, kept where sign-ins are kept
//! (D-516).

use std::future::Future;

use owncord_proto::{SessionId, UserId};

use super::{SignInFlow, SignIns};
use crate::client::ClientHandle;
use crate::error::ClientError;

impl SignInFlow {
    /// Gives `session`, signed in as `user` at the server `key`, its voice
    /// identity key from where sign-ins are kept: a keychain that opened
    /// since the sign-in, or the files the user chose.
    ///
    /// # Errors
    ///
    /// [`ClientError::VoiceNotReady`] when there is no such place,
    /// [`ClientError::VoiceKey`] when it did not take the key, or
    /// [`ClientError::NoSession`].
    pub async fn identity_key(
        &self,
        client: &ClientHandle,
        session: SessionId,
        (key, user): (&str, UserId),
    ) -> Result<(), ClientError> {
        let keychain = self.opened_keychain().await;
        let keychain = keychain.ok_or(ClientError::VoiceNotReady)?;
        client
            .give_identity_key(session, (key, user), keychain)
            .await
    }
}

impl SignIns {
    /// Looks for the voice identity key of `session`, which
    /// [lacks](ClientHandle::lacks_identity_key) it, where sign-ins are kept
    /// now; its calls can start once this is `Ok`.
    ///
    /// # Errors
    ///
    /// As [`SignInFlow::identity_key`]; [`ClientError::VoiceNotReady`] asks
    /// for [`SignIns::keep_in_files`].
    pub fn identity_key(
        &self,
        session: SessionId,
    ) -> impl Future<Output = Result<(), ClientError>> + Send + 'static {
        let this = self.clone();
        async move {
            let account = (this.client.sign_in_of(session)).ok_or(ClientError::NoSession)?;
            let user = account.user.ok_or(ClientError::VoiceNotReady)?;
            let flow = this.flow().await;
            flow.identity_key(&this.client, session, (&account.key, user))
                .await
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use owncord_persist::AppPaths;
    use owncord_proto::ChannelId;
    use owncord_testserver::FakeServer;
    use owncord_transport::{AddrPolicy, PinStore, ServerAddr, Transport};
    use owncord_voice_api::{FakeVoiceEngine, VoiceDirective, output_channel};

    use super::*;
    use crate::client::{Client, ClientTimings, ConnectParams, TeardownKind};
    use crate::flow::SecretStore;
    use crate::test_support::{Scratch, sign_ins_without_store};
    use crate::types::ConnectionState;
    use crate::voice_identity::PeerPinStore;

    const TOKEN: &str = "device-a";

    /// A session of account 7 on a PC without a password store.
    async fn signed_in(h: &ClientHandle, server: &FakeServer) -> SessionId {
        let connector = Arc::new(owncord_testserver::MemConnector::new(server.clone()));
        let profile = format!("fake/{TOKEN}");
        let mut params =
            ConnectParams::over_connector(profile, connector, server.history(), TOKEN.into());
        // Nobody answers there: a server that cannot be told of a sign-out.
        let addr = ServerAddr::parse("127.0.0.1:9", AddrPolicy::default()).unwrap();
        let transport = Transport::new(addr, Arc::new(PinStore::new(None)), Default::default());
        params.media = Some(Arc::new(transport.unwrap()));
        let session = h.connect(params).await.unwrap();
        crate::test_support::signed_in_as(h, session, "chat.example:443", UserId::new(7).unwrap());
        let mut state = h.connection_state(session).unwrap();
        let up = state.wait_for(|s| matches!(s, ConnectionState::Connected { .. }));
        tokio::time::timeout(Duration::from_secs(5), up)
            .await
            .unwrap()
            .unwrap();
        session
    }

    /// The keys the calls that started had.
    fn keys(engine: &FakeVoiceEngine) -> Vec<Vec<u8>> {
        (engine.directives().iter())
            .filter_map(|d| match d {
                VoiceDirective::Connect { security, .. } => {
                    Some(security.identity.expose_pkcs8().to_vec())
                }
                _ => None,
            })
            .collect()
    }

    async fn calls(engine: &FakeVoiceEngine, n: usize) {
        for _ in 0..500 {
            if keys(engine).len() == n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{} calls, not {n}", keys(engine).len());
    }

    /// Without a password store a join waits until the files are chosen;
    /// nothing is saved before. Then it goes through in the same session, and
    /// the next one has the same key without a question.
    #[tokio::test]
    async fn a_session_gets_its_key_once_there_is_a_place_for_it() {
        let root = Scratch::new();
        let paths = AppPaths::from_root(root.path());
        let server = FakeServer::new();
        server.add_account(TOKEN, 7, "me");
        let (tx, rx) = output_channel();
        let engine = Arc::new(FakeVoiceEngine::new(tx));
        let client = Client::start(engine.clone(), rx, ClientTimings::default(), || {}).unwrap();
        let h = client.handle();
        h.set_peer_pins(PeerPinStore::in_memory());
        let signs = sign_ins_without_store(&h, paths.clone()).await;
        let voice = ChannelId::new(10).unwrap();

        let session = signed_in(&h, &server).await;
        let refused = h.join_voice(session, voice).unwrap_err();
        assert_eq!(refused, ClientError::VoiceNotReady);
        assert!(h.lacks_identity_key(session));
        let nowhere = signs.identity_key(session).await;
        assert_eq!(nowhere, Err(ClientError::VoiceNotReady));
        assert!(!paths.sign_ins_dir().exists(), "nothing is saved");

        assert_eq!(signs.keep_in_files().await, SecretStore::Files);
        assert!(h.lacks_identity_key(session));
        assert_eq!(signs.identity_key(session).await, Ok(()));
        assert!(!h.lacks_identity_key(session));
        h.join_voice(session, voice).unwrap();
        calls(&engine, 1).await;

        h.teardown(session, TeardownKind::SwitchServer).await;
        assert!(!h.lacks_identity_key(session));
        let ended = signs.identity_key(session).await;
        assert_eq!(ended, Err(ClientError::NoSession));
        h.ack_session_ended(session);
        let again = signed_in(&h, &server).await;
        assert_eq!(signs.identity_key(again).await, Ok(()));
        h.join_voice(again, voice).unwrap();
        calls(&engine, 2).await;
        let keys = keys(&engine);
        assert_eq!(keys[0], keys[1]);

        // The key goes with the server.
        let files = || std::fs::read_dir(paths.sign_ins_dir()).unwrap().count();
        assert_ne!(files(), 0);
        h.teardown(again, TeardownKind::Forget).await;
        assert_eq!(files(), 0);
    }
}
