//! `owncord-platform` (L1).
//!
//! Owns: Thin OS adapters: keychain stores and sealed-file key storage,
//! owner-only file ACLs, single-instance lock and IPC, deep-link registration,
//! tray, global shortcut and input backends, idle sources, process and
//! media-session enumeration, autostart, taskbar badge, URL and file opening,
//! Mark-of-the-Web, process hardening, crash records, realtime thread limits.
//! The only crate allowed `unsafe` and OS API crates; every `unsafe` block
//! carries a `// SAFETY:` comment.
//!
//! Never: No policy or domain logic; each adapter is a small trait
//! implementation per OS.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
//!
//! Adapters so far: the OS keychain ([`keychain`], KEY-1, KEY-2, KEY-8),
//! owner-only file permissions ([`perms`]) and the single instance
//! ([`instance`], DL-3, DL-4).

#![deny(unsafe_op_in_unsafe_fn)]

pub mod app_sound;
pub mod autostart;
pub mod camera;
#[cfg(windows)]
mod com;
#[cfg(target_os = "linux")]
mod desktop_file;
pub mod global_keys;
pub mod graphics;
pub mod idle;
pub mod install;
pub mod instance;
pub mod keychain;
#[cfg(windows)]
mod media_foundation;
pub mod notify;
pub mod perms;
pub mod player;
pub mod process;
pub mod region;
pub mod scheme;
pub mod screen;
pub mod taskbar;
pub mod tray;
pub mod web_mark;
pub mod window;

pub use keychain::{
    AccountKind, KEYCHAIN_TIMEOUT, Keychain, KeychainAccount, KeyringBackend, MAX_CONCURRENT_CALLS,
    MAX_SECRET_BYTES, PlatformError, SERVICE, SecretBackend,
};
pub use perms::{is_owner_only, restrict_to_owner};
pub use web_mark::mark_downloaded;
