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

pub mod badge;
pub mod event;
pub mod games;
pub mod idle;
pub mod last_run;
pub mod notify;
pub mod tray;

pub use badge::{BadgeUpdate, OVERLAY_SIZE, TaskbarBadge, badge_label, overlay_icon, with_red_dot};
pub use event::{
    NoticeTarget, PLATFORM_EVENT_QUEUE, PlatformEvent, PlatformEventSender, PlatformEvents,
    TrayCommand, platform_events,
};
pub use idle::{AUTO_IDLE_AFTER, AwayWatch, IDLE_POLL, INPUT_THROTTLE};
pub use notify::{
    MAX_BODY_CHARS, MAX_TITLE_CHARS, NoNotifier, Notice, NoticeDraft, NoticePlace, NoticeTag,
    NoticeWords, Notifier, NotifyOptions, SystemNotifier, plain_body,
};
pub use tray::{
    SystemTray, TrayEntry, TrayEntryKind, TrayIcon, TrayMenu, TrayModel, TrayStart, TrayText,
    TrayUpdate,
};
