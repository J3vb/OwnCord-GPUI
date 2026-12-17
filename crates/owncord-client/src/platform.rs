//! The app's door to OS integration (D-43, design note
//! `docs/architecture-notes/platform.md`): the `owncord-desktop` types and,
//! from lane D's adapter PRs, the `owncord-platform` constructors. The app
//! depends on `owncord-client` only (section 2.4).

pub use owncord_desktop::{
    MAX_BODY_CHARS, MAX_COUNTED_UNREAD, MAX_TITLE_CHARS, MessageNotice, NoNotifier, Notice,
    NoticeTag, NoticeTarget, Notifier, PLATFORM_EVENT_QUEUE, Place, PlatformEvent,
    PlatformEventSender, PlatformEvents, TrayCommand, TrayItem, TrayMenu, TrayModel, TrayText,
    platform_events,
};
pub use owncord_text::deep_link::{self, DeepLink, DeepLinkError, InviteCode, LinkHost};
