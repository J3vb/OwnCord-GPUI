//! `owncord-desktop` (L2).
//!
//! Owns: Safe logic over the platform adapters: activity detection rules, push-
//! to-talk state machine, tray menu model, unread badge model, autostart entry
//! content, window preferences, notification text building and escaping, crash
//! log formatting, external-open URL policy.
//!
//! Never: No `unsafe`, no OS API crates, no network.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Platform
//! integration design: `docs/architecture-notes/platform.md`.

pub mod event;
pub mod notify;
pub mod tray;

pub use event::{
    NoticeTarget, PLATFORM_EVENT_QUEUE, PlatformEvent, PlatformEventSender, PlatformEvents,
    TrayCommand, platform_events,
};
pub use notify::{
    MAX_BODY_CHARS, MAX_TITLE_CHARS, MessageNotice, NoNotifier, Notice, NoticeTag, Notifier, Place,
};
pub use tray::{MAX_COUNTED_UNREAD, TrayItem, TrayMenu, TrayModel, TrayText};

// Layer edge from docs/architecture.md section 2.4, declared ahead of use;
// the platform adapters are wired in lane D's next PRs.
use owncord_platform as _;
