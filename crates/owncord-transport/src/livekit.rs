//! LiveKit signalling through the server pin (section 9.3, TLS-1, TLS-7).
//!
//! livekit-net keeps one WebSocket and one HTTP client for the whole
//! process, and the first registration wins (G-012). [`LiveKitClients`] is
//! that pair: one client for every server, which looks up the pin by the
//! URL's host key at each connect and refuses a host without one before any
//! connection is made. Plain `ws`/`http` is allowed only to a loopback IP
//! under the developer setting (NET-2). Errors never carry the URL: its
//! query holds the access token.

use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use livekit_net::{Header, HttpMethod, HttpResponse, WsConnectResult};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};
use url::{Host, Url};

use crate::addr::{AddrPolicy, ServerKey};
use crate::error::{Phase, TransportError};
use crate::pins::PinStore;
use crate::provider::install_crypto_provider;
use crate::tls::pinned_config;
use crate::transport::TransportOptions;
use crate::transport::rest::read_capped;
use crate::ws::{WS_CLOSE_TIMEOUT, WS_SEND_TIMEOUT, dial};

/// Largest LiveKit signalling message. A join reply for a full room (200
/// participants, section 9) stays far below this.
pub const LIVEKIT_MAX_WS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Largest LiveKit HTTP reply (connection validation, region list).
pub const LIVEKIT_MAX_HTTP_BODY_BYTES: u64 = 1024 * 1024;

/// Most headers the SDK may hand over for one request.
const MAX_HEADERS: usize = 32;

/// The clients we registered, set by the first registration attempt
/// (`None` when another client was there first).
static REGISTERED: OnceLock<Option<Registered>> = OnceLock::new();

struct Registered {
    ws: Arc<dyn livekit_net::WsClient>,
    http: Arc<dyn livekit_net::HttpClient>,
}

/// Registers `clients` as the process-wide LiveKit clients. Call once at
/// start, before any room connects.
///
/// Returns `false` when it did not register them: a client was already
/// registered (ours or another), so this call changed nothing.
pub fn register_livekit_clients(clients: &LiveKitClients) -> bool {
    let mut this_call = false;
    REGISTERED.get_or_init(|| {
        if livekit_net::has_ws_client() || livekit_net::has_http_client() {
            return None;
        }
        let ours = Registered {
            ws: clients.ws_client(),
            http: clients.http_client(),
        };
        livekit_net::set_ws_client(Arc::clone(&ours.ws));
        livekit_net::set_http_client(Arc::clone(&ours.http));
        this_call = true;
        Some(ours)
    });
    this_call && livekit_clients_ready()
}

/// Whether our clients serve LiveKit. Checked before every join; `false`
/// refuses the join, so the SDK can never dial with another client. It
/// compares the clients livekit-net resolves with ours (G-202): another
/// registration that won a slot between our check and our set is caught.
#[must_use]
pub fn livekit_clients_ready() -> bool {
    let Some(Some(ours)) = REGISTERED.get() else {
        return false;
    };
    let same_ws = livekit_net::ws_client().is_some_and(|c| same(&c, &ours.ws));
    let same_http = livekit_net::http_client().is_some_and(|c| same(&c, &ours.http));
    same_ws && same_http
}

fn same<T: ?Sized>(a: &Arc<T>, b: &Arc<T>) -> bool {
    std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b))
}

/// The pinned WebSocket and HTTP clients LiveKit signalling uses.
#[derive(Debug, Clone)]
pub struct LiveKitClients {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    pins: Arc<PinStore>,
    options: TransportOptions,
    policy: AddrPolicy,
}

impl LiveKitClients {
    /// Clients that trust what `pins` holds, with the same timeouts and
    /// address policy as the server connections.
    #[must_use]
    pub fn new(pins: Arc<PinStore>, options: TransportOptions, policy: AddrPolicy) -> Self {
        install_crypto_provider();
        Self {
            inner: Arc::new(Inner {
                pins,
                options,
                policy,
            }),
        }
    }

    /// The WebSocket half, as livekit-net takes it.
    #[must_use]
    pub fn ws_client(&self) -> Arc<dyn livekit_net::WsClient> {
        Arc::new(WsClient(Arc::clone(&self.inner)))
    }

    /// The HTTP half, as livekit-net takes it.
    #[must_use]
    pub fn http_client(&self) -> Arc<dyn livekit_net::HttpClient> {
        Arc::new(HttpClient(Arc::clone(&self.inner)))
    }
}

/// Where a URL may be dialled.
struct Target {
    url: Url,
    host: String,
    port: u16,
    /// The pin key, for TLS targets.
    tls: Option<ServerKey>,
}

/// Why a URL is refused before any connection. No variant names the URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Unparsable,
    Scheme,
    Credentials,
    PlainHttp,
    NotPinned,
}

impl Refused {
    fn text(self) -> &'static str {
        match self {
            Self::Unparsable => "voice address is not a URL",
            Self::Scheme => "voice address has an unsupported scheme",
            Self::Credentials => "voice address must not carry credentials",
            Self::PlainHttp => "unencrypted voice address outside the developer setting",
            Self::NotPinned => "voice server certificate is not confirmed",
        }
    }
}

impl From<Refused> for livekit_net::TransportError {
    fn from(r: Refused) -> Self {
        Self::Connection(r.text().to_owned())
    }
}

impl Inner {
    /// Checks `url` against the scheme pair (`tls`, `plain`), the address
    /// policy and the pin store.
    fn target(&self, url: &str, tls: &str, plain: &str) -> Result<Target, Refused> {
        let url = Url::parse(url).map_err(|_| Refused::Unparsable)?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Refused::Credentials);
        }
        let (host, loopback) = match url.host() {
            Some(Host::Domain(d)) => (d.to_owned(), false),
            Some(Host::Ipv4(ip)) => (ip.to_string(), IpAddr::V4(ip).is_loopback()),
            Some(Host::Ipv6(ip)) => (ip.to_string(), IpAddr::V6(ip).is_loopback()),
            None => return Err(Refused::Unparsable),
        };
        let scheme = url.scheme();
        let key = if scheme == tls {
            let key = owncord_parse::pins::url_cert_store_key(&url)
                .filter(|k| !k.is_empty())
                .map(ServerKey::from_store_key)
                .ok_or(Refused::Unparsable)?;
            if self.pins.pin(&key).is_none() {
                return Err(Refused::NotPinned);
            }
            Some(key)
        } else if scheme == plain {
            if !(self.policy.allow_plain_loopback && loopback) {
                return Err(Refused::PlainHttp);
            }
            None
        } else {
            return Err(Refused::Scheme);
        };
        let port = url.port_or_known_default().ok_or(Refused::Scheme)?;
        if port == 0 {
            return Err(Refused::Unparsable);
        }
        Ok(Target {
            url,
            host,
            port,
            tls: key,
        })
    }
}

/// Maps our error to livekit-net's, keeping only what it needs to classify.
fn lk_error(err: &TransportError) -> livekit_net::TransportError {
    match err {
        TransportError::Timeout(_) => livekit_net::TransportError::Timeout,
        TransportError::Closed => livekit_net::TransportError::Closed,
        TransportError::PinRejected(_) => {
            livekit_net::TransportError::Connection(Refused::NotPinned.text().to_owned())
        }
        other => livekit_net::TransportError::Connection(other.to_string()),
    }
}

/// The SDK's headers as a map. `Accept-Encoding` is dropped: the HTTP client
/// has no decoder, so a reply is always the plain body livekit-net expects.
fn header_map(headers: Vec<Header>) -> Result<HeaderMap, livekit_net::TransportError> {
    if headers.len() > MAX_HEADERS {
        return Err(livekit_net::TransportError::Other(
            "too many headers".into(),
        ));
    }
    let mut map = HeaderMap::with_capacity(headers.len());
    for h in headers {
        let name = HeaderName::from_bytes(h.name.as_bytes())
            .map_err(|_| livekit_net::TransportError::Other("bad header name".into()))?;
        let mut value = HeaderValue::from_str(&h.value)
            .map_err(|_| livekit_net::TransportError::Other("bad header value".into()))?;
        if name == reqwest::header::ACCEPT_ENCODING {
            continue;
        }
        if name == reqwest::header::AUTHORIZATION {
            value.set_sensitive(true);
        }
        map.append(name, value);
    }
    Ok(map)
}

struct WsClient(Arc<Inner>);

#[async_trait::async_trait]
impl livekit_net::WsClient for WsClient {
    async fn connect(
        &self,
        url: String,
        headers: Vec<Header>,
        timeout_ms: u64,
    ) -> Result<WsConnectResult, livekit_net::TransportError> {
        let target = self.0.target(&url, "wss", "ws")?;
        let headers = header_map(headers)?;
        let options = self.0.options;
        let budget = Duration::from_millis(timeout_ms).min(
            options
                .connect_timeout
                .saturating_add(options.handshake_timeout),
        );
        let connector = match &target.tls {
            Some(key) => Connector::Rustls(Arc::new(
                pinned_config(key, &self.0.pins, &[b"http/1.1"]).map_err(|e| lk_error(&e))?,
            )),
            None => Connector::Plain,
        };
        let socket = tokio::time::timeout(budget, open_ws(&target, headers, connector, options))
            .await
            .map_err(|_| livekit_net::TransportError::Timeout)?
            .map_err(|e| lk_error(&e))?;
        let (sink, stream) = socket.split();
        Ok(WsConnectResult {
            connection: Arc::new(WsConnection {
                sink: Mutex::new(sink),
                stream: Mutex::new(stream),
                closed: watch::Sender::new(false),
            }),
        })
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn open_ws(
    target: &Target,
    headers: HeaderMap,
    connector: Connector,
    options: TransportOptions,
) -> Result<Socket, TransportError> {
    let mut request = target
        .url
        .as_str()
        .into_client_request()
        .map_err(|e| TransportError::from_ws(&e))?;
    request.headers_mut().extend(headers);
    let tcp = tokio::time::timeout(
        options.connect_timeout,
        dial(&target.host, target.port, options.connect_timeout),
    )
    .await
    .map_err(|_| TransportError::Timeout(Phase::Connect))??;
    let config = WebSocketConfig::default()
        .max_message_size(Some(LIVEKIT_MAX_WS_MESSAGE_BYTES))
        .max_frame_size(Some(LIVEKIT_MAX_WS_MESSAGE_BYTES));
    let handshake = tokio_tungstenite::client_async_tls_with_config(
        request,
        tcp,
        Some(config),
        Some(connector),
    );
    let (socket, _response) = tokio::time::timeout(options.handshake_timeout, handshake)
        .await
        .map_err(|_| TransportError::Timeout(Phase::Handshake))?
        .map_err(|e| TransportError::from_ws(&e))?;
    Ok(socket)
}

struct WsConnection {
    sink: Mutex<SplitSink<Socket, Message>>,
    stream: Mutex<SplitStream<Socket>>,
    /// Set by `close` or a failed send: later sends fail and a pending
    /// `recv` ends, so a peer that never answers cannot hold the socket.
    closed: watch::Sender<bool>,
}

impl WsConnection {
    fn give_up(&self) {
        self.closed.send_replace(true);
    }
}

#[async_trait::async_trait]
impl livekit_net::WsConnection for WsConnection {
    async fn send(&self, frame: Vec<u8>) -> Result<(), livekit_net::TransportError> {
        if *self.closed.borrow() {
            return Err(livekit_net::TransportError::Closed);
        }
        let mut sink = self.sink.lock().await;
        let sent =
            tokio::time::timeout(WS_SEND_TIMEOUT, sink.send(Message::Binary(frame.into()))).await;
        match sent {
            Ok(Ok(())) => Ok(()),
            // A frame cut off mid-write must not be followed by another.
            Ok(Err(e)) => {
                self.give_up();
                Err(lk_error(&TransportError::from_ws(&e)))
            }
            Err(_) => {
                self.give_up();
                Err(livekit_net::TransportError::Timeout)
            }
        }
    }

    async fn recv(&self) -> Result<Option<Vec<u8>>, livekit_net::TransportError> {
        let mut closed = self.closed.subscribe();
        let mut stream = self.stream.lock().await;
        loop {
            let next = tokio::select! {
                _ = closed.wait_for(|c| *c) => return Ok(None),
                next = stream.next() => next,
            };
            match next {
                None | Some(Ok(Message::Close(_))) => return Ok(None),
                Some(Ok(Message::Binary(b))) => return Ok(Some(b.to_vec())),
                // Pings are answered by the library while this is polled;
                // LiveKit signalling sends no text.
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(lk_error(&TransportError::from_ws(&e))),
            }
        }
    }

    async fn close(&self) {
        self.give_up();
        let mut sink = self.sink.lock().await;
        let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, sink.close()).await;
    }
}

struct HttpClient(Arc<Inner>);

#[async_trait::async_trait]
impl livekit_net::HttpClient for HttpClient {
    async fn request(
        &self,
        method: HttpMethod,
        url: String,
        headers: Vec<Header>,
        body: Option<Vec<u8>>,
    ) -> Result<HttpResponse, livekit_net::TransportError> {
        let target = self.0.target(&url, "https", "http")?;
        let headers = header_map(headers)?;
        let client = self.0.http(&target).map_err(|e| lk_error(&e))?;
        let mut request = match method {
            HttpMethod::Get => client.get(target.url),
            HttpMethod::Post => client.post(target.url),
        }
        .headers(headers);
        if let Some(body) = body {
            request = request.body(body);
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| lk_error(&TransportError::from_reqwest(&e, Phase::Request)))?;
        let status = response.status().as_u16();
        let headers: Vec<Header> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                Some(Header {
                    name: name.as_str().to_owned(),
                    value: value.to_str().ok()?.to_owned(),
                })
            })
            .collect();
        let body = match read_capped(&mut response, LIVEKIT_MAX_HTTP_BODY_BYTES).await {
            Ok(body) => body,
            Err(TransportError::BodyTooLarge { .. }) => {
                return Err(livekit_net::TransportError::ResponseTooLarge { headers });
            }
            Err(e) => return Err(lk_error(&e)),
        };
        // Every status is an answer (livekit-net's contract); a redirect is
        // returned as it is, never followed (TLS-9).
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

impl Inner {
    /// A client for one target, built per request: LiveKit makes few HTTP
    /// calls, and each gets a fresh handshake through the pin (TLS-11).
    fn http(&self, target: &Target) -> Result<reqwest::Client, TransportError> {
        let builder = reqwest::Client::builder()
            .https_only(target.tls.is_some())
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .referer(false)
            .connect_timeout(self.options.connect_timeout)
            .timeout(self.options.request_timeout)
            .user_agent(concat!("owncord-native/", env!("CARGO_PKG_VERSION")));
        let builder = match &target.tls {
            Some(key) => builder.tls_backend_preconfigured(pinned_config(
                key,
                &self.pins,
                &[b"h2", b"http/1.1"],
            )?),
            None => builder,
        };
        builder.build().map_err(|_| TransportError::Tls)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::test_pending;

    fn inner(policy: AddrPolicy) -> Inner {
        Inner {
            pins: Arc::new(PinStore::new(None)),
            options: TransportOptions::default(),
            policy,
        }
    }

    fn pinned(inner: &Inner, key: &str) {
        let key = ServerKey::from_store_key(key.to_owned());
        inner.pins.confirm(&test_pending(&key)).unwrap();
    }

    #[test]
    fn only_pinned_hosts_and_known_schemes_are_targets() {
        let i = inner(AddrPolicy::default());
        pinned(&i, "chat.example.com");
        pinned(&i, "chat.example.com:8443");
        let ok = i
            .target(
                "wss://chat.example.com/livekit/rtc?access_token=t",
                "wss",
                "ws",
            )
            .unwrap();
        assert_eq!((ok.host.as_str(), ok.port), ("chat.example.com", 443));
        assert!(
            i.target("wss://CHAT.example.com:443/x", "wss", "ws")
                .is_ok()
        );
        assert!(
            i.target("https://chat.example.com:8443/x", "https", "http")
                .is_ok()
        );
        for (url, why) in [
            ("wss://other.example.com/livekit", Refused::NotPinned),
            ("wss://chat.example.com:8444/livekit", Refused::NotPinned),
            ("https://chat.example.com/livekit", Refused::Scheme),
            ("ftp://chat.example.com/", Refused::Scheme),
            ("wss://u:p@chat.example.com/", Refused::Credentials),
            ("ws://chat.example.com/", Refused::PlainHttp),
            ("ws://127.0.0.1:7880/", Refused::PlainHttp),
            ("not a url", Refused::Unparsable),
        ] {
            assert_eq!(i.target(url, "wss", "ws").err(), Some(why), "{url}");
        }
    }

    #[test]
    fn plain_is_loopback_ip_only_under_the_developer_setting() {
        let i = inner(AddrPolicy {
            allow_plain_loopback: true,
        });
        assert!(i.target("ws://127.0.0.1:7880/rtc", "wss", "ws").is_ok());
        assert!(i.target("http://[::1]:7880/rtc", "https", "http").is_ok());
        assert_eq!(
            i.target("ws://localhost:7880/rtc", "wss", "ws").err(),
            Some(Refused::PlainHttp)
        );
        assert_eq!(
            i.target("ws://10.0.0.2:7880/rtc", "wss", "ws").err(),
            Some(Refused::PlainHttp)
        );
    }

    #[test]
    fn refusals_never_carry_the_url() {
        let i = inner(AddrPolicy::default());
        let err = i
            .target(
                "wss://other.example.com/rtc?access_token=canary-5e1d",
                "wss",
                "ws",
            )
            .err()
            .map(livekit_net::TransportError::from)
            .unwrap();
        let text = err.to_string();
        assert!(!text.contains("canary") && !text.contains("other.example.com"));
    }
}
