// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! The roots, client config and verifier of the public web, never a server
//! pin.

use std::sync::{Arc, OnceLock};

use rustls::client::WebPkiServerVerifier;
use rustls::{ClientConfig, RootCertStore};

use crate::provider::crypto_provider;

/// The Mozilla root list (EXT-4): external sites are checked as a browser
/// would, never against a server pin.
pub(crate) fn web_pki_roots() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    Arc::clone(ROOTS.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(roots)
    }))
}

/// A fresh web-PKI TLS config per client, so session tickets are never
/// shared between clients (and so between partitions).
pub(crate) fn web_pki_config(roots: Arc<RootCertStore>) -> Option<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Some(config)
}

/// The verifier the pinned connections ask whether a certificate is publicly
/// valid, over the same roots (TLS-4).
pub(crate) fn web_pki_verifier() -> Option<Arc<WebPkiServerVerifier>> {
    static VERIFIER: OnceLock<Option<Arc<WebPkiServerVerifier>>> = OnceLock::new();
    VERIFIER
        .get_or_init(|| {
            WebPkiServerVerifier::builder_with_provider(web_pki_roots(), crypto_provider())
                .build()
                .ok()
        })
        .clone()
}
