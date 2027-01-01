//! The iOS store: the keychain items that belong to this app alone. They are
//! not copied to iCloud or to another phone, and can be read from the first
//! unlock after the phone started, also while it is locked: a call goes on
//! then, and the app signs in again when the connection comes back.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;

use apple_native_keyring_store::protected;
use core_foundation::base::TCFType as _;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::{CFString, CFStringRef};
use keyring_core::{CredentialPersistence, Entry, api::CredentialStoreApi};
use security_framework_sys::access_control::kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly;
use security_framework_sys::base::{errSecItemNotFound, errSecSuccess};
use security_framework_sys::item::{
    kSecAttrService, kSecClass, kSecClassGenericPassword, kSecUseDataProtectionKeychain,
};
use security_framework_sys::keychain_item::SecItemUpdate;

use super::{Arc, CredentialStore, PlatformError, SERVICE};

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    /// When an item can be read; `security-framework-sys` has its values only.
    static kSecAttrAccessible: CFStringRef;
}

pub(super) fn open() -> Result<Arc<CredentialStore>, PlatformError> {
    let store = protected::Store::new().map_err(|_| PlatformError::Unavailable("iOS keychain"))?;
    let changed = open_earlier_items();
    if changed != errSecSuccess && changed != errSecItemNotFound {
        tracing::warn!(status = changed, "older keychain items stay as they were");
    }
    Ok(Arc::new(AfterFirstUnlock(store)))
}

/// Makes items of an earlier build, which could be read only while the phone
/// was unlocked, readable like the new ones. Without it they could not be
/// replaced either: the keychain looks for an item with the same rule.
fn open_earlier_items() -> i32 {
    // SAFETY: a constant of the Security framework, there since iOS 9.
    let class = unsafe { CFString::wrap_under_get_rule(kSecClass) };
    // SAFETY: as above.
    let password = unsafe { CFString::wrap_under_get_rule(kSecClassGenericPassword) };
    // SAFETY: as above.
    let service = unsafe { CFString::wrap_under_get_rule(kSecAttrService) };
    // SAFETY: as above; this one since iOS 13.
    let own = unsafe { CFString::wrap_under_get_rule(kSecUseDataProtectionKeychain) };
    // SAFETY: as the first.
    let readable = unsafe { CFString::wrap_under_get_rule(kSecAttrAccessible) };
    // SAFETY: as the first.
    let after_first_unlock =
        unsafe { CFString::wrap_under_get_rule(kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly) };
    let ours = CFString::from_static_string(SERVICE);
    let items = CFDictionary::from_CFType_pairs(&[
        (class.as_CFType(), password.as_CFType()),
        (service.as_CFType(), ours.as_CFType()),
        (own.as_CFType(), CFBoolean::true_value().as_CFType()),
    ]);
    let change = CFDictionary::from_CFType_pairs(&[(readable, after_first_unlock)]);
    // SAFETY: both dictionaries live until the call returns, and hold the keys
    // and values the keychain expects for a search and for a change.
    unsafe { SecItemUpdate(items.as_concrete_TypeRef(), change.as_concrete_TypeRef()) }
}

/// The app's store, whose new items can be read from the first unlock on.
struct AfterFirstUnlock(Arc<protected::Store>);

impl fmt::Debug for AfterFirstUnlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AfterFirstUnlock")
    }
}

impl CredentialStoreApi for AfterFirstUnlock {
    fn vendor(&self) -> String {
        self.0.vendor()
    }

    fn id(&self) -> String {
        self.0.id()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        _modifiers: Option<&HashMap<&str, &str>>,
    ) -> keyring_core::Result<Entry> {
        let policy = HashMap::from([("access-policy", "after-first-unlock-this-device-only")]);
        self.0.build(service, user, Some(&policy))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn persistence(&self) -> CredentialPersistence {
        self.0.persistence()
    }

    fn debug_fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}
