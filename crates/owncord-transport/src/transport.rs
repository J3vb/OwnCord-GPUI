//! The connection factory of one server (TLS-1, TLS-8..11, NET-7): its
//! options, the pinned client and what the replies said about a filter.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use reqwest::StatusCode;
use rustls::ClientConfig;
use tokio::sync::{Notify, watch};

use crate::addr::ServerAddr;
use crate::error::TransportError;
use crate::pins::PinStore;
use crate::provider::install_crypto_provider;
use crate::tls::pinned_config;

mod device_codes;
pub(crate) mod rest;
mod route;
mod sign_in;

/// Default cap for a REST reply body (NET-3).
pub const DEFAULT_MAX_BODY_BYTES: u64 = 4 * 1024 * 1024;

/// How the server and its device lists name this client. The product token is
/// the current client's, which those lists show as the desktop app.
const USER_AGENT: &str = concat!("OwnCord-Client/", env!("CARGO_PKG_VERSION"), " (native)");

/// Timeouts and caps for one server's connections (NET-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransportOptions {
    /// TCP connect, DNS included.
    pub connect_timeout: Duration,
    /// One REST call, body included. For a `GET` it bounds each part: the
    /// wait for the answer and every silence while the body comes.
    pub request_timeout: Duration,
    /// TLS plus WebSocket upgrade.
    pub handshake_timeout: Duration,
    /// REST reply cap unless a call names its own.
    pub max_body_bytes: u64,
    /// An upload that moves no byte for this long is given up.
    pub upload_stall: Duration,
}

impl Default for TransportOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(15),
            handshake_timeout: Duration::from_secs(10),
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            upload_stall: Duration::from_secs(30),
        }
    }
}

/// Builds every connection to one server (TLS-1): REST through a pinned
/// reqwest client, and the WebSocket through the same pin store.
#[derive(Clone)]
pub struct Transport {
    addr: ServerAddr,
    http: reqwest::Client,
    ws_tls: Arc<ClientConfig>,
    pins: Arc<PinStore>,
    options: TransportOptions,
    /// Set once extension media paths proved not to reach the server
    /// (`media.rs`); shared by clones.
    media_suffix_stopped: Arc<AtomicBool>,
    /// Whether something in front of the server answers instead of it;
    /// shared by clones.
    filtered: Arc<watch::Sender<bool>>,
    media_filtered: Arc<Notify>,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transport")
            .field("addr", &self.addr)
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl Transport {
    /// A transport for `addr` that trusts what `pins` holds for its key.
    ///
    /// # Errors
    ///
    /// [`TransportError::Tls`] if the client cannot be built.
    pub fn new(
        addr: ServerAddr,
        pins: Arc<PinStore>,
        options: TransportOptions,
    ) -> Result<Self, TransportError> {
        install_crypto_provider();
        let rest_tls = pinned_config(addr.key(), &pins, &[b"h2", b"http/1.1"])?;
        let ws_tls = pinned_config(addr.key(), &pins, &[b"http/1.1"])?;
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(rest_tls)
            .https_only(addr.is_tls())
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            // TLS-11: no pooled connections, so every REST call does a fresh
            // handshake through the pin verifier; a pin that changed or was
            // forgotten applies to the next call (resumption is off too).
            .pool_max_idle_per_host(0)
            .referer(false)
            .connect_timeout(options.connect_timeout)
            .timeout(options.request_timeout)
            .user_agent(USER_AGENT)
            .build()
            .map_err(|_| TransportError::Tls)?;
        Ok(Self {
            addr,
            http,
            ws_tls: Arc::new(ws_tls),
            pins,
            options,
            media_suffix_stopped: Arc::new(AtomicBool::new(false)),
            filtered: Arc::new(watch::Sender::new(false)),
            media_filtered: Arc::default(),
        })
    }

    /// The server this transport talks to.
    #[must_use]
    pub fn addr(&self) -> &ServerAddr {
        &self.addr
    }

    /// The fingerprint of the certificate trusted for this server now.
    #[must_use]
    pub fn trusted_cert(&self) -> Option<String> {
        self.pins.pin(self.addr.key())
    }

    /// The timeouts and caps in use.
    #[must_use]
    pub fn options(&self) -> TransportOptions {
        self.options
    }

    /// Follows whether a web page answers the API's requests instead of the
    /// server, such as a security filter's. It ends with the next reply of the server itself.
    #[must_use]
    pub fn filtered(&self) -> watch::Receiver<bool> {
        self.filtered.subscribe()
    }

    /// Waits until a picture or file was answered with a web page. A filter
    /// may block only those, so [`Transport::filtered`] does not follow from
    /// it: the next request to the API tells.
    pub async fn media_filtered(&self) {
        self.media_filtered.notified().await;
    }

    /// The error for a page with `status` in place of a picture or file.
    pub(crate) fn media_page(&self, status: StatusCode) -> TransportError {
        self.media_filtered.notify_one();
        TransportError::WebPage {
            status: status.as_u16(),
        }
    }

    fn set_filtered(&self, on: bool) {
        self.filtered
            .send_if_modified(|was| std::mem::replace(was, on) != on);
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }

    pub(crate) fn media_suffix_stopped(&self) -> &AtomicBool {
        &self.media_suffix_stopped
    }

    pub(crate) fn ws_tls(&self) -> Arc<ClientConfig> {
        Arc::clone(&self.ws_tls)
    }
}
