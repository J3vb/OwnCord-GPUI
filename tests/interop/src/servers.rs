//! The engine's view of the client's session-to-server map, as the app
//! has it (`owncord-app`'s `voice::EngineServers`; a test crate cannot link
//! the app), and a keychain in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_client::ServerMap;
use owncord_platform::{PlatformError, SecretBackend};
use owncord_proto::SessionId;
use owncord_transport::ServerAddr;
use owncord_voice::SessionServers;
use secrecy::SecretString;

/// The client's [`ServerMap`] (kept by `Client::start_with_servers`) as
/// the engine reads it.
#[derive(Debug)]
pub struct EngineServers(pub Arc<ServerMap>);

impl SessionServers for EngineServers {
    fn server(&self, session: SessionId) -> Option<ServerAddr> {
        self.0.server(session)
    }
}

/// A keychain backend that keeps its entries in memory: a CI runner has no
/// keychain session, and the identity key of a test process should die with
/// it (every process is a new device).
#[derive(Debug, Default)]
pub struct MemoryBackend(Mutex<HashMap<String, String>>);

impl SecretBackend for MemoryBackend {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(account)
            .map(|v| SecretString::from(v.as_str())))
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(account);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::load_identity;
    use owncord_platform::Keychain;
    use owncord_proto::UserId;

    #[test]
    fn the_engine_sees_no_server_for_an_unknown_session() {
        let servers = EngineServers(ServerMap::new());
        assert!(servers.server(SessionId::new(1).unwrap()).is_none());
    }

    #[tokio::test]
    async fn the_identity_key_is_made_once_and_kept() {
        let kc = Keychain::new(Arc::new(MemoryBackend::default()));
        let user = UserId::new(3).unwrap();
        let a = load_identity(&kc, user, "127.0.0.1:1").await.unwrap();
        let b = load_identity(&kc, user, "127.0.0.1:1").await.unwrap();
        assert_eq!(a.public, b.public);
        let other = load_identity(&kc, user, "127.0.0.1:2").await.unwrap();
        assert_ne!(a.public, other.public);
    }
}
