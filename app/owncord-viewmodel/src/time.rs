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

/// The label of `local` seen on `today`.
pub fn time_label(local: DateTime, today: Date) -> TimeLabel {
    let clock = clock(local);
    let date = local.date();
    if date == today {
        return TimeLabel::Today(clock);
    }
    if today.yesterday().is_ok_and(|y| y == date) {
        return TimeLabel::Yesterday(clock);
    }
    TimeLabel::Other(format!("{} {clock}", iso_date(date)))
}

/// The clock time at `unix_ms` in `tz`, and its date unless that is today
/// (the end of a mute).
pub fn time_and_day(unix_ms: i64, tz: &TimeZone) -> Option<(String, Option<String>)> {
    let local = tz.to_datetime(Timestamp::from_millisecond(unix_ms).ok()?);
    let date = local.date();
    let shown = (date != today(tz)).then(|| iso_date(date));
    Some((clock(local), shown))
}

fn iso_date(date: Date) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// A day divider's day, split so the UI layer words "Today" and
/// "Yesterday".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DayLabel {
    /// Today.
    Today,
    /// Yesterday.
    Yesterday,
    /// Another day, written out ("Monday 14 December 2026").
    Other(String),
}

/// The divider label of `date` seen on `today`.
pub fn day_label(date: Date, today: Date) -> DayLabel {
    if date == today {
        return DayLabel::Today;
    }
    if today.yesterday().is_ok_and(|y| y == date) {
        return DayLabel::Yesterday;
    }
    DayLabel::Other(date.strftime("%A %-d %B %Y").to_string())
}

/// The full date and time a hovered time shows ("Monday 14 December 2026
/// 18:14").
pub fn full_date_time(local: DateTime) -> String {
    local.strftime("%A %-d %B %Y %H:%M").to_string()
}

/// A day in a list ("18 Dec 2026").
pub fn short_date(date: Date) -> String {
    date.strftime("%-d %b %Y").to_string()
}

/// The clock time alone ("18:14"), as follow-up lines show it on hover.
pub fn clock(local: DateTime) -> String {
    format!("{:02}:{:02}", local.hour(), local.minute())
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_dm_time_parses_or_is_none() {
        assert_eq!(parse_rfc3339("2026-12-19T10:00:00Z"), Some(1_797_674_400));
        assert_eq!(parse_rfc3339(""), None);
        assert_eq!(parse_rfc3339("yesterday"), None);
    }

    #[test]
    fn days_are_today_yesterday_or_written_out() {
        let today = date(2026, 12, 17);
        assert_eq!(day_label(today, today), DayLabel::Today);
        assert_eq!(day_label(date(2026, 12, 16), today), DayLabel::Yesterday);
        assert_eq!(
            day_label(date(2026, 12, 14), today),
            DayLabel::Other("Monday 14 December 2026".into())
        );
        let t = date(2026, 12, 14).at(18, 4, 0, 0);
        assert_eq!(full_date_time(t), "Monday 14 December 2026 18:04");
        assert_eq!(clock(t), "18:04");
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
