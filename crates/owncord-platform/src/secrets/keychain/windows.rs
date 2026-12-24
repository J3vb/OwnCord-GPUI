//! The Windows store: Credential Manager.

use super::{Arc, CredentialStore, PlatformError};

pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
    let store: Arc<CredentialStore> = windows_native_keyring_store::Store::new()
        .map_err(|_| PlatformError::Unavailable("Credential Manager"))?;
    Ok(store)
}
