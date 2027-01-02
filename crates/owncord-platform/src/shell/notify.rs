//! OS notification adapters (design note `docs/architecture/platform.md`
//! section 5, D-40).
//!
//! The adapter only shows, replaces and withdraws plain-text notices by tag
//! and reports which tag was clicked. What a notice says and where a click
//! leads are decided above it (`owncord-desktop::notify`). Every call queues
//! the work for one worker task, or for the system itself, and never blocks.

use std::sync::Arc;

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub use ios::{CenterNotifier, allowed, ask};
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{BusNotifier, NotifyError};
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{NotifyError, ToastNotifier, allowed, set_process_app_id};

/// Notices queued for the worker before new ones are dropped.
pub const NOTICE_QUEUE: usize = 16;
/// Tags whose notice id is remembered, newest first; an older notice can no
/// longer be replaced, withdrawn or clicked through.
pub const REMEMBERED_NOTICES: usize = 256;

/// Ends the group in a notice's tag; what a tag names after it never holds
/// one.
pub const GROUP_END: char = '\u{1f}';

/// The group of the notice with `tag`: all of a group can go at once.
fn group_of(tag: &str) -> &str {
    tag.split_once(GROUP_END).map_or(tag, |(group, _)| group)
}

/// A notice as the adapter shows it: plain, already bounded text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNotice {
    /// Replaces the earlier notice with the same tag. Its group is what
    /// stands before the first [`GROUP_END`].
    pub tag: Arc<str>,
    /// The headline (never read as markup).
    pub title: String,
    /// The body, plain text; the adapter escapes it where the OS reads
    /// markup.
    pub body: String,
    /// The `owncord-next://` link a click opens where the OS launches links
    /// itself (Windows) or gives back (an iPhone); Linux reports the click by
    /// tag instead.
    pub launch: Option<String>,
}

/// Fixed parts of every notice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyOptions {
    /// The application name the notification server shows.
    pub app_name: String,
    /// The desktop entry / app id (`com.owncord.native`).
    pub app_id: String,
    /// The label of the click action, where the server shows one.
    pub open_label: String,
}

/// Called on the worker with the tag of a clicked notice and the activation
/// token the desktop gave for the click, if any.
pub type ClickHandler = Arc<dyn Fn(Arc<str>, Option<String>) + Send + Sync>;

/// Escapes the three characters a notification server that advertises
/// `body-markup` reads as markup. `&` first, so an entity is not escaped
/// twice.
pub fn escape_body_markup(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    for c in body.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}
