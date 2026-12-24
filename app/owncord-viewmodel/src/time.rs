//! The time zone, the calendar day and relative times. How a date or a clock
//! time is written is `formats`.

use std::time::Duration;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;

pub(crate) mod formats;
pub(crate) mod server;
pub(crate) mod told;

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

/// `unix` seconds in `tz`; `None` out of range.
pub fn local_time(unix: i64, tz: &TimeZone) -> Option<DateTime> {
    Timestamp::from_second(unix).ok().map(|t| tz.to_datetime(t))
}

/// The unit of a relative time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelUnit {
    /// Seconds.
    Second,
    /// Minutes.
    Minute,
    /// Hours.
    Hour,
    /// Days.
    Day,
    /// Months (30 days).
    Month,
    /// Years (365 days).
    Year,
}

/// `unix` relative to `now` (both Unix seconds), as the current client's
/// `<t:..:R>` does (J3vb/OwnCord `Client/src/lib/text/discordTimestamp.ts`):
/// the largest unit the gap fills, rounded. `None` is "now"; otherwise
/// whether it is in the future, the count and the unit.
pub fn relative(unix: i64, now: i64) -> Option<(bool, i64, RelUnit)> {
    const UNITS: [(RelUnit, i64); 6] = [
        (RelUnit::Year, 365 * 86_400),
        (RelUnit::Month, 30 * 86_400),
        (RelUnit::Day, 86_400),
        (RelUnit::Hour, 3_600),
        (RelUnit::Minute, 60),
        (RelUnit::Second, 1),
    ];
    let diff = i128::from(unix) - i128::from(now);
    if diff == 0 {
        return None;
    }
    let abs = diff.abs();
    let (unit, size) = UNITS
        .into_iter()
        .find(|&(_, size)| abs >= i128::from(size))
        .unwrap_or((RelUnit::Second, 1));
    let size = i128::from(size);
    let n = (abs + size / 2) / size;
    Some((diff > 0, i64::try_from(n).unwrap_or(i64::MAX), unit))
}

/// An RFC 3339 time (a DM's last message time) as Unix seconds; `None`
/// when empty or malformed.
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    text.parse::<Timestamp>().ok().map(|t| t.as_second())
}

/// An RFC 3339 time as Unix milliseconds; `None` when malformed.
pub(crate) fn parse_ms(text: &str) -> Option<i64> {
    text.parse::<Timestamp>()
        .ok()
        .map(Timestamp::as_millisecond)
}

/// How long something took or takes, as a clock counts it: `0:42`, `3:15`,
/// `1:02:03`.
pub fn clock(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The current Unix time in seconds.
pub fn now_unix() -> i64 {
    Timestamp::now().as_second()
}

/// `ms` (Unix milliseconds) as the clock time of a log line in `tz`, with
/// its milliseconds; empty out of range.
pub fn log_time(ms: i64, tz: &TimeZone) -> String {
    Timestamp::from_millisecond(ms).map_or_else(
        |_| String::new(),
        |t| tz.to_datetime(t).strftime("%H:%M:%S%.3f").to_string(),
    )
}

/// The current Unix time in milliseconds.
pub fn now_unix_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// A day divider's day, split so the UI layer words "Today" and
/// "Yesterday".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayLabel {
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// Another day, written out ("Monday, 14 December 2026").
    Other(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dm_time_parses_or_is_none() {
        assert_eq!(parse_rfc3339("2026-12-19T10:00:00Z"), Some(1_797_674_400));
        assert_eq!(parse_rfc3339(""), None);
        assert_eq!(parse_rfc3339("yesterday"), None);
        assert_eq!(parse_ms("1970-01-01T00:00:01.250Z"), Some(1_250));
    }

    #[test]
    fn a_clock_shows_hours_from_the_first_on() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(3_599), "59:59");
        assert_eq!(clock(3_600), "1:00:00");
        assert_eq!(clock(36_000 + 62), "10:01:02");
    }

    #[test]
    fn a_log_time_has_its_milliseconds() {
        let tz = TimeZone::fixed(jiff::tz::offset(1));
        assert_eq!(log_time(1_797_942_131_204, &tz), "13:22:11.204");
        assert_eq!(log_time(i64::MAX, &tz), "");
    }

    #[test]
    fn relative_times_take_the_largest_whole_unit() {
        assert_eq!(relative(100, 100), None);
        assert_eq!(
            relative(100 + 3 * 86_400, 100),
            Some((true, 3, RelUnit::Day))
        );
        assert_eq!(relative(100, 100 + 5_400), Some((false, 2, RelUnit::Hour)));
        assert_eq!(relative(130, 100), Some((true, 30, RelUnit::Second)));
        assert_eq!(
            relative(i64::MIN, i64::MAX).map(|r| r.2),
            Some(RelUnit::Year)
        );
    }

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
}
