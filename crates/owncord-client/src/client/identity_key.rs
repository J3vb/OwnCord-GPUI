//! The voice identity key of a session: loaded at its start, again after a
//! load that failed, or later when it signed in with no place to keep one
//! (D-516).

use std::sync::{Arc, Mutex};

use owncord_platform::Keychain;
use owncord_proto::{SessionId, UserId};
use owncord_voice_api::CallSecurity;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::{AccountData, ClientHandle, lock};
use crate::error::ClientError;
use crate::voice::VoiceOrchestrator;
use crate::voice_identity::{IdentityError, LoadedIdentity, PeerPinStore, load_identity};

/// Where a session's voice identity key comes from, kept for the session's
/// life so that a failed load can be tried again.
pub(super) struct IdentitySource {
    user: UserId,
    host: String,
    keychain: Keychain,
    pins: Arc<PeerPinStore>,
    pub(super) load: Mutex<LoadState>,
}

pub(super) struct LoadState {
    pub(super) running: bool,
    /// What the last finished load ran into.
    pub(super) failed: Option<IdentityError>,
}

impl IdentitySource {
    /// The key of `user` at `host` in `keychain`, about to be loaded.
    fn new(user: UserId, host: &str, keychain: Keychain, pins: Arc<PeerPinStore>) -> Arc<Self> {
        Arc::new(Self {
            user,
            host: host.to_owned(),
            keychain,
            pins,
            load: Mutex::new(LoadState {
                running: true,
                failed: None,
            }),
        })
    }

    pub(super) async fn load(&self) -> Result<LoadedIdentity, IdentityError> {
        load_identity(&self.keychain, self.user, &self.host).await
    }

    /// Sets the session's call security from a load's result. On failure
    /// joins stay refused.
    pub(super) fn set(
        &self,
        voice: &VoiceOrchestrator,
        session: SessionId,
        result: Result<LoadedIdentity, IdentityError>,
    ) {
        *lock(&self.load) = LoadState {
            running: false,
            failed: result.as_ref().err().copied(),
        };
        match result {
            Ok(identity) => {
                let security = CallSecurity {
                    me: self.user,
                    identity: identity.secret,
                    pins: self.pins.book(&self.host),
                };
                if let Err(e) = voice.set_security(session, security) {
                    tracing::warn!(error = %e, "voice identity not accepted");
                }
            }
            Err(e) => tracing::warn!(error = %e, "voice identity unavailable; voice stays off"),
        }
    }
}

/// A session's first voice identity key load and how far it got.
pub(super) struct IdentityLoad {
    pub(super) source: Arc<IdentitySource>,
    key: IdentityKeyState,
}

enum IdentityKeyState {
    /// Loaded before the session started; `auth` carries its public key.
    Ready(Result<LoadedIdentity, IdentityError>),
    /// Still loading when the session had to start.
    Later(JoinHandle<Result<LoadedIdentity, IdentityError>>),
}

impl IdentityLoad {
    /// Sets the session's call security once the key is there: at once
    /// when it was loaded before the session started, else from a task of
    /// its own, which the client's root token ends. On failure joins stay
    /// refused.
    pub(super) fn finish(
        self,
        voice: Arc<VoiceOrchestrator>,
        session: SessionId,
        stop: CancellationToken,
    ) {
        let Self { source, key } = self;
        match key {
            IdentityKeyState::Ready(result) => source.set(&voice, session, result),
            IdentityKeyState::Later(mut load) => {
                // detached: ends with the load or the client; a panic leaves the session's
                // calls refused.
                tokio::spawn(async move {
                    // Cancel safety: `cancelled` loses nothing, and the load
                    // is aborted when the client stops first.
                    tokio::select! {
                        () = stop.cancelled() => load.abort(),
                        joined = &mut load => {
                            let result = joined.unwrap_or(Err(IdentityError::Keychain));
                            source.set(&voice, session, result);
                        }
                    }
                });
            }
        }
    }
}

impl ClientHandle {
    /// Loads the voice identity key of `params`' account when the peer pin
    /// store is set, waiting at most [`super::ClientTimings::identity`] so the
    /// session's `auth` carries the public key (E2E-3); a load still
    /// running then goes on in its own task.
    pub(super) async fn load_identity_for(
        &self,
        public_key: &mut Option<String>,
        account: Option<&AccountData>,
    ) -> Option<IdentityLoad> {
        let account = account?;
        let pins = lock(&self.inner.peer_pins).clone()?;
        let keychain = account.keychain.clone();
        let source = IdentitySource::new(account.user, &account.host, keychain, pins);
        let loading = Arc::clone(&source);
        let mut load = tokio::spawn(async move { loading.load().await });
        let key = match tokio::time::timeout(self.inner.timings.identity, &mut load).await {
            Ok(joined) => {
                let result = joined.unwrap_or(Err(IdentityError::Keychain));
                if let Ok(identity) = &result {
                    public_key.get_or_insert_with(|| identity.public.clone());
                }
                IdentityKeyState::Ready(result)
            }
            Err(_) => {
                tracing::info!("voice identity key still loading; signing in without it");
                IdentityKeyState::Later(load)
            }
        };
        Some(IdentityLoad { source, key })
    }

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
        let pins = pins.ok_or(ClientError::VoiceNotReady)?;
        let source = IdentitySource::new(user, host, keychain.clone(), pins);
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
