//! The voice identity key of a session that signed in with no place to keep
//! one (D-516).

use std::sync::{Arc, Mutex};

use owncord_platform::Keychain;
use owncord_proto::{SessionId, UserId};

use super::{AccountData, ClientHandle, IdentitySource, LoadState, lock};
use crate::error::ClientError;

impl ClientHandle {
    /// Whether `session` signed in with no place to keep its voice identity
    /// key: its joins answer [`ClientError::VoiceNotReady`] until
    /// [`SignIns::identity_key`](crate::flow::SignIns::identity_key) found
    /// one.
    pub fn lacks_identity_key(&self, session: SessionId) -> bool {
        let reg = lock(&self.inner.registry);
        (reg.sessions.get(&session)).is_some_and(|e| e.identity.is_none())
    }

    /// Gives `session`, signed in as `user` at `host`, its voice identity key
    /// from `keychain`, made there on first use. The session goes on as it
    /// is: every announce of a call carries the key.
    pub(crate) async fn give_identity_key(
        &self,
        session: SessionId,
        (host, user): (&str, UserId),
        keychain: Keychain,
    ) -> Result<(), ClientError> {
        let pins = lock(&self.inner.peer_pins).clone();
        let source = Arc::new(IdentitySource {
            user,
            host: host.to_owned(),
            keychain: keychain.clone(),
            pins: pins.ok_or(ClientError::VoiceNotReady)?,
            load: Mutex::new(LoadState {
                running: true,
                failed: None,
            }),
        });
        let identity = source.load().await.map_err(ClientError::VoiceKey)?;
        {
            let mut reg = lock(&self.inner.registry);
            let entry = (reg.sessions.get_mut(&session)).ok_or(ClientError::NoSession)?;
            if entry.identity.is_some() {
                return Ok(());
            }
            entry.identity = Some(Arc::clone(&source));
            // Forgetting the server removes the key again.
            if let (None, Some(server)) = (&entry.account, &entry.media) {
                entry.account = Some(AccountData {
                    api: Arc::clone(server) as _,
                    keychain,
                    user,
                    host: host.to_owned(),
                    dirs: Vec::new(),
                    blobs: None,
                    warm: None,
                });
            }
        }
        source.set(&self.inner.voice, session, Ok(identity));
        Ok(())
    }
}
