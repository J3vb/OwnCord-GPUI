//! Message time labels, as the message header writes them (J3vb/OwnCord
//! `Client/src/features/messaging/formatting.ts`, `formatMessageTimestamp`):
//! "Today at 14:34", "Yesterday at 14:34", or the date and time.
//!
//! Step 1 writes 24-hour times and ISO dates; the system region's formats
//! arrive with `owncord-platform`'s region support (section 10.5).

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

/// A message time, split so the UI layer words it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeLabel {
    /// Today; the clock time.
    Today(String),
    /// Yesterday; the clock time.
    Yesterday(String),
    /// Older (or in the future); date and clock time.
    Other(String),
}

/// Today's date in `tz`.
pub fn today(tz: &TimeZone) -> Date {
    tz.to_datetime(Timestamp::now()).date()
}

/// The label of `local` seen on `today`.
pub fn time_label(local: DateTime, today: Date) -> TimeLabel {
    let clock = format!("{:02}:{:02}", local.hour(), local.minute());
    let date = local.date();
    if date == today {
        return TimeLabel::Today(clock);
    }
    if today.yesterday().is_ok_and(|y| y == date) {
        return TimeLabel::Yesterday(clock);
    }
    TimeLabel::Other(format!(
        "{:04}-{:02}-{:02} {clock}",
        date.year(),
        date.month(),
        date.day()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn labels_follow_the_calendar_day() {
        let today = date(2026, 3, 1);
        let at = |d: Date, h, m| d.at(h, m, 0, 0);
        assert_eq!(
            time_label(at(today, 9, 5), today),
            TimeLabel::Today("09:05".into())
        );
        // The day before the first of a month is yesterday, not "older".
        assert_eq!(
            time_label(at(date(2026, 2, 28), 23, 59), today),
            TimeLabel::Yesterday("23:59".into())
        );
        assert_eq!(
            time_label(at(date(2026, 2, 27), 0, 0), today),
            TimeLabel::Other("2026-02-27 00:00".into())
        );
    }
}
