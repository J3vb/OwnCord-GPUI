//! The iOS store: the keychain items that belong to this app alone. They are
//! not copied to iCloud and can be read only while the phone is unlocked.

use super::{Arc, CredentialStore, PlatformError};

pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
    let store: Arc<CredentialStore> = apple_native_keyring_store::protected::Store::new()
        .map_err(|_| PlatformError::Unavailable("iOS keychain"))?;
    Ok(store)
}
