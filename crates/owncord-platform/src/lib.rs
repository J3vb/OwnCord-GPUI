//! `owncord-platform` (L1).
//!
//! Owns: Thin OS adapters: the keychain, owner-only file permissions, the
//! single instance, deep-link registration, autostart entries, the tray,
//! global keys, idle time, cameras, screen and app sound capture, the
//! graphics card list, notifications, the taskbar, window requests, the
//! region format, the mark on downloaded files, YouTube's player in a web
//! view, facts about this process and where the app is installed.
//! The only crate allowed `unsafe` and OS API crates; every `unsafe` block
//! carries a `// SAFETY:` comment.
//!
//! Not here yet: sealed-file key storage, process hardening, native crash
//! records, media-session enumeration and realtime thread limits.
//!
//! Never: No policy or domain logic; each adapter is a small trait
//! implementation per OS.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

#![deny(unsafe_op_in_unsafe_fn)]

pub mod app_sound;
pub mod autostart;
pub mod camera;
pub mod crash;
pub mod global_keys;
pub mod graphics;
pub mod idle;
pub mod install;
pub mod instance;
pub mod keychain;
pub mod launchers;
#[cfg(target_os = "linux")]
mod linux;
pub mod notify;
pub mod perms;
pub mod player;
pub mod process;
pub mod programs;
pub mod region;
pub mod scheme;
pub mod screen;
pub mod system_record;
pub mod taskbar;
pub mod tray;
pub mod web_mark;
pub mod window;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux::{desktop_file, gst};
#[cfg(windows)]
use self::windows::{com, media_foundation};

pub use keychain::{
    AccountKind, KEYCHAIN_TIMEOUT, Keychain, KeychainAccount, KeyringBackend, MAX_CONCURRENT_CALLS,
    MAX_SECRET_BYTES, PlatformError, SERVICE, SecretBackend,
};
pub use perms::{is_owner_only, restrict_to_owner};
pub use web_mark::mark_downloaded;
