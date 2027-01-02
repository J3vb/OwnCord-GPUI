//! `owncord-platform` (L1).
//!
//! Owns: Thin OS adapters: the keychain, owner-only file permissions, the
//! single instance, deep-link registration, autostart entries, the tray,
//! global keys, idle time, the songs media players play, the display that stays on, cameras, screen and app
//! sound capture, the graphics card list, network changes, notifications, the
//! taskbar, window requests, the region format, the mark on downloaded files,
//! YouTube's player in a web view, facts about this process, its limits and
//! the system, and where the app is installed.
//! The only crate allowed `unsafe` and OS API crates; every `unsafe` block
//! carries a `// SAFETY:` comment.
//!
//! Never: No policy or domain logic; each adapter is a small trait
//! implementation per OS.
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.

#![deny(unsafe_op_in_unsafe_fn)]
#![cfg_attr(
    target_os = "ios",
    allow(
        dead_code,
        unfulfilled_lint_expectations,
        reason = "iOS has no global keys and no sound of other apps here, and its cameras have no modes to pick from; what only those need stays unused"
    )
)]

mod capture;
pub mod install;
#[cfg(target_os = "linux")]
mod linux;
mod machine;
mod secrets;
mod shell;
#[cfg(windows)]
mod windows;

pub use capture::{app_sound, camera, screen};
pub use install::{autostart, instance, scheme};
pub use machine::{
    crash, graphics, idle, launchers, network, players, process, programs, realtime, region,
    sound_session, stack, system, system_record,
};
pub use secrets::{keychain, perms, web_mark};
pub use shell::{display_on, global_keys, notify, player, taskbar, tray, window};

#[cfg(target_os = "linux")]
use self::linux::{desktop_file, gst};
#[cfg(windows)]
use self::windows::{com, media_foundation, user};

pub use keychain::{
    AccountKind, KEYCHAIN_TIMEOUT, Keychain, KeychainAccount, KeyringBackend, MAX_CONCURRENT_CALLS,
    MAX_SECRET_BYTES, PlatformError, SERVICE, SecretBackend,
};
pub use perms::{is_owner_only, keep_to_owner, restrict_to_owner};
pub use web_mark::mark_downloaded;
