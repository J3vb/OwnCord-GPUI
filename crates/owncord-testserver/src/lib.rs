//! `owncord-testserver` (dev).
//!
//! Owns: The real-server Docker harness and the scripted fake server used by
//! session and integration tests, an account over a slow keychain, sign-in
//! results and certificate prompts.
//!
//! Never: Never a normal dependency of a production crate (dev-dependencies
//! only).
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
//!
//! The fake server ([`FakeServer`]) is reachable two ways: in memory
//! ([`MemConnector`]) for tests under paused tokio time, and over local TLS
//! with an rcgen certificate ([`TlsFake`]) for the real transport path.

pub mod account;
pub mod clock;
pub mod mem;
pub mod server;
pub mod signin;

use std::net::SocketAddr;
use std::sync::Arc;

use owncord_transport::test_support::TlsWsListener;
use owncord_transport::{
    AddrPolicy, PinSnapshot, PinStore, ServerAddr, Transport, TransportError, TransportOptions,
    fingerprint_hex,
};
use tokio::task::JoinHandle;

pub use account::SlowAccount;
pub use clock::ManualClock;
pub use mem::{MemConnector, MemFrame, MemServerEnd};
pub use owncord_transport::test_support::pending_cert;
pub use server::{FakeServer, HISTORY_PAGE, MOVED, Script, ServerConn, VirtualDevice};
pub use signin::{FAKE_TOKEN, FakeSignIn};

/// Errors building the TLS fake.
#[derive(Debug, thiserror::Error)]
pub enum FakeError {
    /// The certificate could not be generated.
    #[error("certificate generation failed")]
    Cert,
    /// The listener or transport failed.
    #[error(transparent)]
    Transport(#[from] TransportError),
    /// The address did not parse.
    #[error("bad address")]
    Addr,
}

/// The fake server behind a local TLS WebSocket listener.
#[derive(Debug)]
pub struct TlsFake {
    /// The server state.
    pub server: FakeServer,
    addr: SocketAddr,
    cert_der: Vec<u8>,
    accept: JoinHandle<()>,
}

impl TlsFake {
    /// Binds a listener on 127.0.0.1 with a fresh self-signed certificate.
    ///
    /// # Errors
    ///
    /// [`FakeError`] when the certificate or listener cannot be built.
    pub async fn start(server: FakeServer) -> Result<Self, FakeError> {
        let ck = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
            .map_err(|_| FakeError::Cert)?;
        let cert_der = ck.cert.der().to_vec();
        let key_der = ck.signing_key.serialize_der();
        let listener = TlsWsListener::bind(cert_der.clone(), key_der).await?;
        let addr = listener.local_addr();
        let s = server.clone();
        let accept = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok(ws) => s.attach(ServerConn::Tls(Box::new(ws))),
                    // A failed handshake (for example a refused pin) ends
                    // only that connection.
                    Err(_) => continue,
                }
            }
        });
        Ok(Self {
            server,
            addr,
            cert_der,
            accept,
        })
    }

    /// The listening address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The certificate's fingerprint as the pin store records it.
    pub fn fingerprint(&self) -> String {
        fingerprint_hex(&self.cert_der)
    }

    /// A transport that pins `fingerprint` for this server (pass
    /// [`TlsFake::fingerprint`] to trust it, anything else to see a pin
    /// change).
    ///
    /// # Errors
    ///
    /// [`FakeError`] when the transport cannot be built.
    pub fn transport(
        &self,
        fingerprint: &str,
    ) -> Result<(Arc<Transport>, Arc<PinStore>), FakeError> {
        let addr = ServerAddr::parse(&self.addr.to_string(), AddrPolicy::default())
            .map_err(|_| FakeError::Addr)?;
        let mut snapshot = PinSnapshot::default();
        snapshot
            .certs
            .insert(addr.key().as_str().to_owned(), fingerprint.to_owned());
        let pins = Arc::new(PinStore::from_snapshot(snapshot, None).map_err(|_| FakeError::Addr)?);
        let t = Transport::new(addr, Arc::clone(&pins), TransportOptions::default())?;
        Ok((Arc::new(t), pins))
    }
}

impl Drop for TlsFake {
    fn drop(&mut self) {
        self.accept.abort();
    }
}
