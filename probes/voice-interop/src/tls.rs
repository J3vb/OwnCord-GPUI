//! Certificate pinning for local tests against a self-signed OwnCord server:
//! the leaf certificate's SHA-256 must equal `--pin` (colon or plain hex).
//! Signatures are still checked with the provider's algorithms. Also serves
//! the LiveKit signalling socket through livekit-net's hook, so `/livekit`
//! behind the same self-signed server works.

use std::sync::Arc;

use aws_lc_rs::digest::{digest, SHA256};
use futures_util::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

pub fn parse_pin(text: &str) -> anyhow::Result<[u8; 32]> {
    let hex: String = text.chars().filter(|c| *c != ':').collect();
    anyhow::ensure!(hex.len() == 64, "pin must be 32 bytes of hex");
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)?;
    }
    Ok(out)
}

#[derive(Debug)]
struct Pinned {
    pin: [u8; 32],
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if digest(&SHA256, end_entity.as_ref()).as_ref() == self.pin {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::General("certificate does not match --pin".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(m, c, d, &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn pinned_config(pin: [u8; 32]) -> Arc<ClientConfig> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .expect("safe protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { pin, provider }))
        .with_no_client_auth();
    config.resumption = rustls::client::Resumption::disabled();
    Arc::new(config)
}

/// LiveKit signalling over our pinned TLS (livekit-net 0.2.0 WsClient hook).
pub struct PinnedWs(pub Arc<ClientConfig>);

type Stream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Conn {
    sink: Mutex<futures_util::stream::SplitSink<Stream, Message>>,
    stream: Mutex<futures_util::stream::SplitStream<Stream>>,
}

#[async_trait::async_trait]
impl livekit_net::WsConnection for Conn {
    async fn send(&self, frame: Vec<u8>) -> Result<(), livekit_net::TransportError> {
        self.sink
            .lock()
            .await
            .send(Message::Binary(frame.into()))
            .await
            .map_err(|e| livekit_net::TransportError::Other(e.to_string()))
    }
    async fn recv(&self) -> Result<Option<Vec<u8>>, livekit_net::TransportError> {
        let mut stream = self.stream.lock().await;
        loop {
            match stream.next().await {
                None | Some(Ok(Message::Close(_))) => return Ok(None),
                Some(Ok(Message::Binary(b))) => return Ok(Some(b.to_vec())),
                Some(Ok(_)) => continue,
                Some(Err(e)) => return Err(livekit_net::TransportError::Other(e.to_string())),
            }
        }
    }
    async fn close(&self) {
        let _ = self.sink.lock().await.close().await;
    }
}

#[async_trait::async_trait]
impl livekit_net::WsClient for PinnedWs {
    async fn connect(
        &self,
        url: String,
        headers: Vec<livekit_net::Header>,
        timeout_ms: u64,
    ) -> Result<livekit_net::WsConnectResult, livekit_net::TransportError> {
        let err = |e: String| livekit_net::TransportError::Other(e);
        let mut request = url.into_client_request().map_err(|e| err(e.to_string()))?;
        for h in headers {
            let name =
                tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(h.name.as_bytes())
                    .map_err(|e| err(e.to_string()))?;
            request
                .headers_mut()
                .insert(name, h.value.parse().map_err(|_| err("bad header".into()))?);
        }
        let connector = tokio_tungstenite::Connector::Rustls(self.0.clone());
        let fut =
            tokio_tungstenite::connect_async_tls_with_config(request, None, false, Some(connector));
        let (ws, _) = tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), fut)
            .await
            .map_err(|_| err("connect timeout".into()))?
            .map_err(|e| err(e.to_string()))?;
        let (sink, stream) = ws.split();
        Ok(livekit_net::WsConnectResult {
            connection: Arc::new(Conn {
                sink: Mutex::new(sink),
                stream: Mutex::new(stream),
            }),
        })
    }
}
