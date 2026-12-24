//! TOFU certificate pinning (TLS-2..5, TLS-11, TLS-13).
//!
//! The verifier decides inside the handshake with the shared
//! `owncord_parse::pins::decide`: a first-use or changed certificate fails
//! the handshake, so no application byte reaches an unconfirmed server. The
//! failure carries a typed [`PinRejected`] holding an opaque [`crate::PendingCert`],
//! which is the only input [`PinStore::confirm`] accepts. Deciding never
//! writes a pin except the public-CA renewal rule (TLS-4); the verifier does
//! no I/O and hands changes to an injected [`PinSink`](crate::PinSink) (TLS-13). An invite
//! link can answer a first use beforehand ([`PinStore::vouch`]).

use std::sync::Arc;

use owncord_parse::pins::Observed;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{Resumption, WebPkiServerVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, OtherError, SignatureScheme};

use crate::addr::ServerKey;
use crate::error::TransportError;
use crate::pins::{PinRejected, PinStore, fingerprint_hex};
use crate::provider::crypto_provider;
use crate::web_pki::web_pki_verifier;

/// Accepts exactly the pinned certificate for one server (or a public-CA
/// renewal of a publicly valid pin); everything else fails the handshake
/// with [`PinRejected`].
#[derive(Debug)]
pub(crate) struct PinVerifier {
    key: ServerKey,
    store: Arc<PinStore>,
    web_pki: Option<Arc<WebPkiServerVerifier>>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Public validity counts for DNS names only, never IP hosts (TLS-4).
        let web_pki_valid = matches!(server_name, ServerName::DnsName(_))
            && self.web_pki.as_ref().is_some_and(|v| {
                v.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
                    .is_ok()
            });
        let observed = Observed {
            fingerprint: fingerprint_hex(end_entity.as_ref()),
            web_pki_valid,
        };
        match self.store.evaluate(&self.key, &observed) {
            Ok(()) => Ok(ServerCertVerified::assertion()),
            Err(pending) => Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(PinRejected(pending))),
            ))),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &crypto_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &crypto_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A client config that trusts exactly the pin for `key`, with session
/// resumption disabled (TLS-11) and the given ALPN list.
pub(crate) fn pinned_config(
    key: &ServerKey,
    store: &Arc<PinStore>,
    alpn: &[&[u8]],
) -> Result<ClientConfig, TransportError> {
    let verifier = PinVerifier {
        key: key.clone(),
        store: Arc::clone(store),
        web_pki: web_pki_verifier(),
    };
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| TransportError::Tls)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    config.resumption = Resumption::disabled();
    config.enable_early_data = false;
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::tests::key;

    #[test]
    fn pinned_config_disables_resumption() {
        let store = Arc::new(PinStore::new(None));
        let config = pinned_config(&key("chat.example.org"), &store, &[b"h2"]).unwrap();
        assert!(!config.enable_early_data);
        assert_eq!(config.alpn_protocols, vec![b"h2".to_vec()]);
        assert!(format!("{:?}", config.resumption).contains("Disabled"));
    }
}
