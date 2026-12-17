//! Voice plumbing the app needs from the client (section 9.3, D-59): which
//! server each live session is signed in to, and the process-wide LiveKit
//! signalling clients over the app's certificate pins.
//!
//! The voice engine resolves a token's URL against the session's server
//! (TLS-7). The client keeps [`ServerMap`] itself: an entry is added in the
//! registry section that makes a session visible and removed in the one
//! that starts its teardown, so the map answers for every session a join
//! can name, through socket reconnects, and for none after teardown.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use owncord_proto::SessionId;
use owncord_transport::{
    AddrPolicy, LiveKitClients, PinStore, ServerAddr, TransportOptions, livekit_clients_ready,
    register_livekit_clients,
};

/// Which server each live session is signed in to.
#[derive(Debug, Default)]
pub struct ServerMap(Mutex<HashMap<SessionId, ServerAddr>>);

impl ServerMap {
    /// An empty map, to hand to the engine and the client.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The server of `session`; `None` for a session the client does not
    /// hold (never started, or torn down).
    #[must_use]
    pub fn server(&self, session: SessionId) -> Option<ServerAddr> {
        self.lock().get(&session).cloned()
    }

    pub(crate) fn insert(&self, session: SessionId, server: ServerAddr) {
        self.lock().insert(session, server);
    }

    pub(crate) fn remove(&self, session: SessionId) {
        self.lock().remove(&session);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionId, ServerAddr>> {
        // Critical sections only insert, remove or read one entry.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Registers the process-wide LiveKit signalling clients over `pins`, with
/// the same timeouts and address policy as the sign-in flow's server
/// connections (D-54). Call once at start, before any join. Returns whether
/// our clients serve LiveKit afterwards (`livekit_clients_ready`): `true`
/// also when an earlier call of ours registered them, `false` when another
/// client was first, and every join is then refused by the engine.
///
/// Builds two small client objects and sets two process-wide slots; it
/// starts no runtime, socket or libwebrtc.
pub fn register_voice_signalling(pins: Arc<PinStore>) -> bool {
    let clients = LiveKitClients::new(pins, TransportOptions::default(), AddrPolicy::default());
    register_livekit_clients(&clients) || livekit_clients_ready()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn addr(text: &str) -> ServerAddr {
        ServerAddr::parse(text, AddrPolicy::default()).unwrap()
    }

    /// A second registration by this process is not a foreign client:
    /// both calls answer that our clients serve LiveKit.
    #[test]
    fn registering_twice_still_reports_our_clients() {
        let pins = Arc::new(PinStore::new(None));
        assert!(register_voice_signalling(Arc::clone(&pins)));
        assert!(register_voice_signalling(pins));
    }

    #[test]
    fn sessions_added_and_removed_mid_run_resolve_to_their_own_server() {
        let map = ServerMap::new();
        assert!(map.server(sid(1)).is_none(), "an unknown session");
        map.insert(sid(1), addr("https://chat.example.org:8443"));
        map.insert(sid(2), addr("https://other.example.com"));
        assert_eq!(
            map.server(sid(1)).unwrap().key().as_str(),
            "chat.example.org:8443"
        );
        assert_eq!(
            map.server(sid(2)).unwrap().key().as_str(),
            "other.example.com"
        );
        map.remove(sid(1));
        assert!(map.server(sid(1)).is_none());
        assert_eq!(
            map.server(sid(2)).unwrap().key().as_str(),
            "other.example.com"
        );
        assert!(map.server(sid(3)).is_none(), "never added");
    }
}
