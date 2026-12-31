//! The times the server writes, read and worded for the devices list and the
//! sign-in notice.

use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use super::formats::TimeFormats;
use super::{TimeLabel, local_time, parse_rfc3339, today};

/// A time the server wrote, as Unix seconds: RFC 3339, or SQLite's
/// `YYYY-MM-DD HH:MM:SS` in UTC.
#[must_use]
pub fn parse_server_time(text: &str) -> Option<i64> {
    parse_rfc3339(text).or_else(|| {
        let utc: DateTime = text.trim().replacen(' ', "T", 1).parse().ok()?;
        Some(TimeZone::UTC.to_timestamp(utc).ok()?.as_second())
    })
}

/// The label of a server time in `tz`; `None` when it is empty or
/// malformed.
#[must_use]
pub fn server_time_label(text: &str, times: &TimeFormats, tz: &TimeZone) -> Option<TimeLabel> {
    let local = local_time(parse_server_time(text)?, tz)?;
    Some(times.time_label(local, today(tz)))
}

/// The day of a server time in `tz` ("18 Dec 2026"); `None` as for
/// [`server_time_label`].
#[must_use]
pub fn server_date(text: &str, times: &TimeFormats, tz: &TimeZone) -> Option<String> {
    let local = local_time(parse_server_time(text)?, tz)?;
    Some(times.medium_date(local.date()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_time_formats_of_the_server_read_as_utc() {
        let want = Some(1_797_674_400);
        assert_eq!(parse_server_time("2026-12-19T10:00:00Z"), want);
        assert_eq!(parse_server_time("2026-12-19T12:00:00+02:00"), want);
        assert_eq!(parse_server_time("2026-12-19 10:00:00"), want);
        assert_eq!(parse_server_time(""), None);
        assert_eq!(parse_server_time("soon"), None);
        let times = TimeFormats::default();
        assert_eq!(server_time_label("soon", &times, &TimeZone::UTC), None);
        assert_eq!(
            server_date("2026-12-18 10:00:00", &times, &TimeZone::UTC).as_deref(),
            Some("Dec 18, 2026")
        );
    }
}
