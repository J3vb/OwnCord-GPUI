//! The one rustls `CryptoProvider` (TLS-6): aws-lc-rs, installed once.

use std::sync::{Arc, OnceLock};

use rustls::crypto::CryptoProvider;

static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();

/// The aws-lc-rs provider every config in this crate is built with. The
/// first call also installs it as the process default, for libraries that
/// build their own configs (LiveKit); if something else installed a default
/// first, this crate still uses aws-lc-rs explicitly.
pub fn crypto_provider() -> Arc<CryptoProvider> {
    Arc::clone(PROVIDER.get_or_init(|| {
        let provider = rustls::crypto::aws_lc_rs::default_provider();
        // An Err means a default already exists; ours is passed explicitly.
        let _ = provider.clone().install_default();
        Arc::new(provider)
    }))
}

/// Installs the provider at start-up. Idempotent and cheap after the first
/// call.
pub fn install_crypto_provider() {
    let _ = crypto_provider();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_once_and_is_the_default() {
        install_crypto_provider();
        install_crypto_provider();
        let ours = crypto_provider();
        assert!(Arc::ptr_eq(&ours, &crypto_provider()));
        assert!(CryptoProvider::get_default().is_some());
    }
}
