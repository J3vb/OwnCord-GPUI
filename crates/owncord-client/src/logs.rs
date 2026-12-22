//! The client's log as the app and its settings page use it: where the
//! files are, and the newest lines kept in memory for the page (UI-43).
//! What is written into it is decided by the app's tracing set-up.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use owncord_persist::AppPaths;
pub use owncord_persist::{LOG_FILE_BYTES, LOG_FILES, RollingLog, ensure_log_dir};

use crate::persistence::PersistRoot;

/// The base name of the client's log files.
pub const CLIENT_LOG: &str = "client";

/// Lines kept in memory.
const KEPT_LINES: usize = 1_000;
/// The longest text of a line, in characters.
const LINE_CHARS: usize = 2_000;

/// The log folder under `root`; `None` when the system names no home.
#[must_use]
pub fn logs_dir(root: &PersistRoot) -> Option<PathBuf> {
    match root {
        PersistRoot::Discover => AppPaths::discover().ok().map(|p| p.logs_dir()),
        PersistRoot::At(dir) => Some(AppPaths::from_root(dir).logs_dir()),
    }
}

/// How serious a line is, least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Details for finding a fault (and anything below).
    Debug,
    /// What happens.
    Info,
    /// Something went wrong and the client goes on.
    Warn,
    /// Something does not work.
    Error,
}

impl LogLevel {
    /// The level of a settings value (`debug`, `info`, `warn`, `error`).
    #[must_use]
    pub fn from_setting(id: &str) -> Option<Self> {
        Some(match id {
            "debug" => Self::Debug,
            "info" => Self::Info,
            "warn" => Self::Warn,
            "error" => Self::Error,
            _ => return None,
        })
    }

    /// The word in the log.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// When, in Unix milliseconds.
    pub at_ms: i64,
    /// How serious.
    pub level: LogLevel,
    /// The part of the client it is from.
    pub part: Arc<str>,
    /// The message with its values.
    pub text: Arc<str>,
}

/// The newest lines of the log. Shared by every thread that logs and the
/// settings page; a lock is held only to push or copy.
#[derive(Debug, Default)]
pub struct LogRing {
    lines: Mutex<VecDeque<LogLine>>,
    changes: AtomicU64,
}

impl LogRing {
    /// Adds a line; the oldest goes when there are too many. Its text comes
    /// from [`one_line`].
    pub fn push(&self, line: LogLine) {
        let mut lines = self.lock();
        if lines.len() >= KEPT_LINES {
            lines.pop_front();
        }
        lines.push_back(line);
        self.changes.fetch_add(1, Ordering::Release);
    }

    /// The kept lines, oldest first.
    #[must_use]
    pub fn lines(&self) -> Vec<LogLine> {
        self.lock().iter().cloned().collect()
    }

    /// Forgets the kept lines; the files stay.
    pub fn clear(&self) {
        self.lock().clear();
        self.changes.fetch_add(1, Ordering::Release);
    }

    /// Goes up with every change, so a page can tell whether to read again.
    #[must_use]
    pub fn changes(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<LogLine>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `text` as one line of the log (LOG-4): what would start another line or
/// turn the reading direction becomes a space, and a very long text is cut.
#[must_use]
pub fn one_line(text: &str) -> String {
    let breaks = |c: char| {
        c.is_control()
            || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    let mut chars = text.chars();
    let mut line: String = (chars.by_ref().take(LINE_CHARS))
        .map(|c| if breaks(c) { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        line.push('…');
    }
    line
}

/// The part of the client a tracing target names: the module under one of
/// our crates (`owncord_client::images::store` is `images`), the crate
/// itself without its prefix, or another library's crate.
#[must_use]
pub fn part_of(target: &str) -> &str {
    let mut names = target.split("::");
    let krate = names.next().unwrap_or(target);
    let ours = (krate.strip_prefix("owncord_")).or_else(|| krate.strip_prefix("feat_"));
    match (ours, names.next()) {
        (Some(_), Some(module)) => module,
        (Some(short), None) => short,
        (None, _) => krate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> LogLine {
        LogLine {
            at_ms: 0,
            level: LogLevel::Info,
            part: Arc::from("net"),
            text: Arc::from(text),
        }
    }

    #[test]
    fn the_ring_keeps_the_newest_lines_and_counts_changes() {
        let ring = LogRing::default();
        for n in 0..KEPT_LINES + 2 {
            ring.push(line(&n.to_string()));
        }
        let lines = ring.lines();
        assert_eq!(lines.len(), KEPT_LINES);
        assert_eq!(&*lines[0].text, "2");
        let before = ring.changes();
        ring.clear();
        assert!(ring.lines().is_empty());
        assert_ne!(ring.changes(), before);
    }

    #[test]
    fn a_text_stays_one_line_and_is_cut_between_characters() {
        let cut = one_line(&"é".repeat(LINE_CHARS + 5));
        assert_eq!(cut.chars().count(), LINE_CHARS + 1);
        assert!(cut.ends_with('…'));
        let whole = "é".repeat(LINE_CHARS);
        assert_eq!(one_line(&whole), whole);
        assert_eq!(one_line("a\r\nb\u{2028}c\u{202e}d"), "a  b c d");
    }

    #[test]
    fn a_target_becomes_a_short_part() {
        assert_eq!(part_of("owncord_client::images::store"), "images");
        assert_eq!(part_of("owncord_voice"), "voice");
        assert_eq!(part_of("feat_chat"), "chat");
        assert_eq!(part_of("gpui::window"), "gpui");
        assert_eq!(part_of(""), "");
    }
}
