//! The two pieces of the app the test needs and the app does not have yet
//! (`owncord-app` wires them at the voice step): the session-to-server map
//! the engine resolves a token's URL against, and a keychain in memory.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use owncord_platform::{PlatformError, SecretBackend};
use owncord_proto::SessionId;
use owncord_transport::ServerAddr;
use owncord_voice::SessionServers;
use secrecy::SecretString;

/// Which server each live session is signed in to.
#[derive(Debug, Default)]
pub struct ServerMap(Mutex<HashMap<SessionId, ServerAddr>>);

impl ServerMap {
    /// Records the server of `session`. Call it before the first join.
    pub fn set(&self, session: SessionId, server: ServerAddr) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session, server);
    }
}

impl SessionServers for ServerMap {
    fn server(&self, session: SessionId) -> Option<ServerAddr> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&session)
            .cloned()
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
    use owncord_transport::AddrPolicy;
    use std::sync::Arc;

    #[test]
    fn a_session_resolves_to_its_server() {
        let map = ServerMap::default();
        let s = SessionId::new(1).unwrap();
        assert!(map.server(s).is_none());
        let addr =
            ServerAddr::parse("https://chat.example.org:8443", AddrPolicy::default()).unwrap();
        map.set(s, addr.clone());
        assert_eq!(map.server(s).unwrap().key(), addr.key());
        assert!(map.server(SessionId::new(2).unwrap()).is_none());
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
