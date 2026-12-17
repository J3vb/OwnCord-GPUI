//! A client registered before ours (G-012): ours is not registered, and
//! voice reports not ready, so no join can dial through the other client.
//! Its own test binary: livekit-net keeps one client of each kind per
//! process.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::sync::Arc;

use livekit_net::{Header, WsConnectResult};
use owncord_transport::{
    AddrPolicy, LiveKitClients, PinStore, TransportOptions, livekit_clients_ready,
    register_livekit_clients,
};

struct Other;

#[async_trait::async_trait]
impl livekit_net::WsClient for Other {
    async fn connect(
        &self,
        _url: String,
        _headers: Vec<Header>,
        _timeout_ms: u64,
    ) -> Result<WsConnectResult, livekit_net::TransportError> {
        Err(livekit_net::TransportError::Closed)
    }
}

#[test]
fn a_foreign_client_registered_first_keeps_voice_off() {
    livekit_net::set_ws_client(Arc::new(Other));
    let ours = LiveKitClients::new(
        Arc::new(PinStore::new(None)),
        TransportOptions::default(),
        AddrPolicy::default(),
    );
    assert!(!register_livekit_clients(&ours));
    assert!(!livekit_clients_ready());
    // Not even the free HTTP slot is taken: nothing of ours is half-set.
    assert!(!livekit_net::has_http_client());
}
