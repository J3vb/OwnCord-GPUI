//! The Linux store: the Secret Service on the session bus.

use super::{Arc, CredentialStore, PlatformError};

pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
    let store: Arc<CredentialStore> = zbus_secret_service_keyring_store::Store::new()
        .map_err(|_| PlatformError::Unavailable("no Secret Service on the session bus"))?;
    Ok(store)
}
