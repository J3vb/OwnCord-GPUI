//! The media libraries say the same line again for each frame that goes
//! wrong: a hundred a second, which would push all else out of the log. Such
//! a line is written once, and then once a minute with how often it came.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::Metadata;

use super::{MEDIA_CAP, MEDIA_TARGETS};

/// The least time between two equal lines.
const EVERY: Duration = Duration::from_secs(60);

/// How many different lines are remembered.
const REMEMBERED: usize = 64;

/// The lines of the media libraries that were written lately.
#[derive(Default)]
pub(super) struct Repeats(Mutex<HashMap<String, Line>>);

struct Line {
    written: Instant,
    /// How often it came since.
    more: u64,
}

impl Repeats {
    /// What is written of `text`, which comes `now`: nothing when it was
    /// written lately.
    pub(super) fn line(&self, meta: &Metadata<'_>, text: String, now: Instant) -> Option<String> {
        // Details that a developer asked for are all written.
        if *meta.level() > MEDIA_CAP {
            return Some(text);
        }
        self.line_of(meta.target(), text, now)
    }

    fn line_of(&self, target: &str, text: String, now: Instant) -> Option<String> {
        if !MEDIA_TARGETS.iter().any(|t| target.starts_with(t)) {
            return Some(text);
        }
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(line) = lines.get_mut(&text) {
            if now.saturating_duration_since(line.written) < EVERY {
                line.more += 1;
                return None;
            }
            line.written = now;
            return Some(match std::mem::take(&mut line.more) {
                0 => text,
                more => format!("{text} ({more} more since the last one)"),
            });
        }
        if lines.len() >= REMEMBERED {
            let oldest = lines.iter().min_by_key(|(_, l)| l.written);
            if let Some(oldest) = oldest.map(|(text, _)| text.clone()) {
                lines.remove(&oldest);
            }
        }
        let line = Line {
            written: now,
            more: 0,
        };
        lines.insert(text.clone(), line);
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_line_that_goes_on_is_written_once_a_minute_with_its_count() {
        let (repeats, start) = (Repeats::default(), Instant::now());
        let line =
            |text: &str, at| repeats.line_of("libwebrtc::native", text.to_owned(), start + at);
        let mut written = Vec::new();
        // 10,000 in 200 seconds, and one much later.
        for n in 0..10_000 {
            written.extend(line("failed", n * 20 * MS));
        }
        written.extend(line("failed", 10_000 * 1_000 * MS));
        written.extend(line("failed", 20_000 * 1_000 * MS));
        assert_eq!(
            written,
            [
                "failed",
                "failed (2999 more since the last one)",
                "failed (2999 more since the last one)",
                "failed (2999 more since the last one)",
                "failed (999 more since the last one)",
                "failed",
            ]
        );
    }

    #[test]
    fn lines_that_differ_each_time_are_all_written_and_not_kept_for_good() {
        let (repeats, start) = (Repeats::default(), Instant::now());
        for n in 0..1_000 {
            let line = format!("packet {n} lost");
            let written = repeats.line_of("libwebrtc::native", line.clone(), start + n * MS);
            assert_eq!(written, Some(line));
        }
        assert_eq!(repeats.0.lock().unwrap().len(), REMEMBERED);
    }
}
