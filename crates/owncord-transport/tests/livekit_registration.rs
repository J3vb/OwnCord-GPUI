//! The process-global LiveKit registration (G-012), in its own test binary:
//! livekit-net keeps one client of each kind per process.

#![allow(clippy::unwrap_used, reason = "tests")]

use std::sync::Arc;

use owncord_transport::{
    AddrPolicy, LiveKitClients, PinStore, TransportOptions, livekit_clients_ready,
    register_livekit_clients,
};

fn clients() -> LiveKitClients {
    LiveKitClients::new(
        Arc::new(PinStore::new(None)),
        TransportOptions::default(),
        AddrPolicy::default(),
    )
}

#[test]
fn our_clients_register_once_and_report_ready() {
    assert!(!livekit_clients_ready());
    assert!(register_livekit_clients(&clients()));
    assert!(livekit_clients_ready());
    // A second registration changes nothing and says so.
    assert!(!register_livekit_clients(&clients()));
    assert!(livekit_clients_ready());
    assert!(livekit_net::has_ws_client() && livekit_net::has_http_client());
}
