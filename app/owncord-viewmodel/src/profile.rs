//! What a profile derives from a member: how long they have been here.
//!
//! The age is counted as J3vb/OwnCord (AGPL-3.0) does:
//! `Client/src/features/profiles/userProfileDeck.ts`.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use owncord_text::TimestampStyle;

use crate::TimeFormats;

/// When a member joined and how long ago, in whole months.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Joined {
    /// The date in words.
    pub date: String,
    /// Whole years.
    pub years: i32,
    /// Whole months past those years; both 0 below a month.
    pub months: i32,
}

impl Joined {
    /// From the server's `created_at`; `None` when it is not a time.
    #[must_use]
    pub fn of(created_at: &str, times: &TimeFormats, tz: &TimeZone) -> Option<Self> {
        let at: Timestamp = created_at.parse().ok()?;
        let local = tz.to_datetime(at);
        let today = tz.to_datetime(Timestamp::now()).date();
        let (years, months) = age(local.date(), today);
        Some(Self {
            date: times.styled(local, TimestampStyle::LongDate),
            years,
            months,
        })
    }
}

fn age(from: Date, to: Date) -> (i32, i32) {
    let months = (i32::from(to.year()) - i32::from(from.year())) * 12 + i32::from(to.month())
        - i32::from(from.month())
        - i32::from(to.day() < from.day());
    let months = months.max(0);
    (months / 12, months % 12)
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn the_age_counts_whole_months_only() {
        let from = date(2025, 3, 14);
        for (to, want) in [
            (date(2025, 3, 14), (0, 0)),
            (date(2025, 4, 13), (0, 0)),
            (date(2025, 4, 14), (0, 1)),
            (date(2026, 3, 13), (0, 11)),
            (date(2026, 3, 14), (1, 0)),
            (date(2026, 12, 23), (1, 9)),
            (date(2024, 1, 1), (0, 0)),
        ] {
            assert_eq!(age(from, to), want, "{to}");
        }
    }

    #[test]
    fn a_time_that_cannot_be_read_gives_nothing() {
        let times = TimeFormats::default();
        assert!(Joined::of("", &times, &TimeZone::UTC).is_none());
        let j = Joined::of("2025-03-14T10:00:00Z", &times, &TimeZone::UTC).unwrap();
        assert!(j.date.contains("2025"), "{}", j.date);
    }
}
