//! Message time labels, as the message header writes them (J3vb/OwnCord
//! `Client/src/features/messaging/formatting.ts`, `formatMessageTimestamp`):
//! "Today at 14:34", "Yesterday at 14:34", or the date and time.
//!
//! Step 1 writes 24-hour times and ISO dates; the system region's formats
//! arrive with `owncord-platform`'s region support (section 10.5).

use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Time};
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

/// How long until the next day starts in `tz`, so "Today" and "Yesterday"
/// labels can be refreshed then.
pub fn until_tomorrow(tz: &TimeZone) -> Duration {
    until_next_day(tz, Timestamp::now())
}

/// How long from `now` until the next day starts in `tz`. At least one
/// millisecond; a day whose start cannot be computed counts as 24 hours.
pub fn until_next_day(tz: &TimeZone, now: Timestamp) -> Duration {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    let next = tz
        .to_datetime(now)
        .date()
        .tomorrow()
        .ok()
        .and_then(|d| tz.to_timestamp(d.to_datetime(Time::midnight())).ok());
    next.and_then(|n| Duration::try_from(now.duration_until(n)).ok())
        .unwrap_or(DAY)
        .max(Duration::from_millis(1))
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
    fn the_next_day_starts_at_local_midnight() {
        let tz = TimeZone::fixed(jiff::tz::offset(2));
        // 23:59:30 local (21:59:30 UTC): 30 s to go.
        let now: Timestamp = "2026-12-16T21:59:30Z".parse().unwrap();
        assert_eq!(until_next_day(&tz, now), Duration::from_secs(30));
        // Exactly midnight: a whole day to the next one.
        let now: Timestamp = "2026-12-16T22:00:00Z".parse().unwrap();
        assert_eq!(until_next_day(&tz, now), Duration::from_secs(24 * 3600));
        // After the wait the date has moved on.
        let now: Timestamp = "2026-12-16T12:34:56Z".parse().unwrap();
        let later = now
            .checked_add(jiff::SignedDuration::try_from(until_next_day(&tz, now)).unwrap())
            .unwrap();
        assert_eq!(
            tz.to_datetime(later).date(),
            tz.to_datetime(now).date().tomorrow().unwrap()
        );
    }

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
