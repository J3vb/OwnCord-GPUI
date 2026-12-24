//! The client's requests over plain HTTP to a server on this computer, for
//! tests above `owncord-client`, which do not name the transport.

use std::sync::Arc;

use owncord_platform::{Keychain, KeyringBackend};
use owncord_transport::{
    AddrPolicy, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
};

use crate::SignInFlow;

/// Production takes no plain HTTP.
const PLAIN: AddrPolicy = AddrPolicy {
    allow_plain_loopback: true,
};

/// A transport to the HTTP server on `port` of this computer, for
/// [`ConnectParams::media`](crate::ConnectParams::media).
///
/// # Errors
///
/// When it cannot be built.
pub fn local_transport(port: u16) -> Result<Arc<Transport>, TransportError> {
    let addr = ServerAddr::parse(&format!("http://127.0.0.1:{port}"), PLAIN)
        .map_err(|_| TransportError::ForeignOrigin)?;
    let pins = Arc::new(PinStore::new(None));
    Ok(Arc::new(Transport::new(
        addr,
        pins,
        TransportOptions::default(),
    )?))
}

/// The app's sign-in for such a server, at `http://127.0.0.1:<port>`, or for
/// one whose certificate is in `pins`. It keeps tokens until it is dropped.
pub fn local_sign_in(pins: Arc<PinStore>) -> SignInFlow {
    let keychain = KeyringBackend::in_memory().map(|b| Keychain::new(Arc::new(b)));
    SignInFlow::new(pins, keychain.ok(), PLAIN)
}
