//! `TimeFormats`: dates and times as the user's region writes them (D-238),
//! as the current client's `lib/text/timeFormat.ts` and
//! `features/messaging/formatting.ts` do (J3vb/OwnCord). ICU's own data
//! holds the formats, so the names of days and months are the region's too.

use icu_calendar::Iso;
use icu_datetime::fieldsets::{MDE, T, YMD, YMDE, YMDET, YMDT};
use icu_datetime::input::{Date as IcuDate, DateTime as IcuDateTime, Time as IcuTime};
use icu_datetime::options::{Alignment, YearStyle};
use icu_datetime::preferences::HourCycle;
use icu_datetime::{DateTimeFormatter, DateTimeFormatterPreferences, NoCalendarFormatter};
use icu_locale_core::Locale;
use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use owncord_text::TimestampStyle;

use crate::time::{DayLabel, TimeLabel, today};

/// The order of a written date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateOrder {
    /// The region's.
    #[default]
    Region,
    /// 14/12/2026.
    DayFirst,
    /// 12/14/2026.
    MonthFirst,
    /// 2026-12-14.
    YearFirst,
}

/// The clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClockCycle {
    /// The one the dates' region uses.
    #[default]
    Region,
    /// 6:04 PM.
    Twelve,
    /// 18:04.
    TwentyFour,
}

/// The region to write in when the OS names none that ICU knows.
const FALLBACK: &str = "en-US";

struct Icu {
    clock: NoCalendarFormatter<T>,
    seconds: NoCalendarFormatter<T>,
    /// "14/12/2026".
    numeric: DateTimeFormatter<YMD>,
    /// "14 December 2026", with and without the time.
    written: DateTimeFormatter<YMD>,
    written_time: DateTimeFormatter<YMDT>,
    /// "14 Dec 2026, 18:14".
    medium_time: DateTimeFormatter<YMDT>,
    /// "Monday, 14 December 2026", with and without the time.
    full: DateTimeFormatter<YMDE>,
    /// "Fri 28 Nov", with and without the year.
    short_day: DateTimeFormatter<MDE>,
    short_day_year: DateTimeFormatter<YMDE>,
    /// "14 Dec 2026".
    medium: DateTimeFormatter<YMD>,
    full_time: DateTimeFormatter<YMDET>,
}

/// How dates and times are written. Built again only when the settings
/// change; writing one is cheap enough for every drawn row.
pub struct TimeFormats {
    /// `None` when ICU could not build them: ISO dates and a 24-hour clock.
    icu: Option<Icu>,
}

impl std::fmt::Debug for TimeFormats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TimeFormats").finish_non_exhaustive()
    }
}

/// Year first and a 24-hour clock, until the app sets the user's.
impl Default for TimeFormats {
    fn default() -> Self {
        Self::new(None, DateOrder::YearFirst, ClockCycle::Region)
    }
}

impl TimeFormats {
    /// The formats of `region` (a BCP 47 tag), or of the English region that
    /// has the chosen `order`.
    #[must_use]
    pub fn new(region: Option<&str>, order: DateOrder, clock: ClockCycle) -> Self {
        let tag = match order {
            DateOrder::Region => region.filter(|r| known(r)).unwrap_or(FALLBACK),
            DateOrder::DayFirst => "en-GB",
            DateOrder::MonthFirst => "en-US",
            DateOrder::YearFirst => "en-CA",
        };
        let cycle = match (clock, order) {
            (ClockCycle::Twelve, _) => Some(HourCycle::H12),
            // Who writes the year first expects this clock.
            (ClockCycle::TwentyFour, _) | (ClockCycle::Region, DateOrder::YearFirst) => {
                Some(HourCycle::H23)
            }
            (ClockCycle::Region, _) => None,
        };
        Self {
            icu: Icu::new(tag, cycle),
        }
    }

    /// The clock time alone ("18:14"), as follow-up lines show it on hover.
    #[must_use]
    pub fn clock(&self, local: DateTime) -> String {
        self.write(local, "%H:%M", |f, at| f.clock.format(&at.time).to_string())
    }

    /// The numeric date ("14/12/2026").
    #[must_use]
    pub fn date(&self, date: Date) -> String {
        self.write(
            date.to_datetime(jiff::civil::Time::midnight()),
            "%F",
            |f, at| f.numeric.format(at).to_string(),
        )
    }

    /// The date with a short month and the time ("14 Dec 2026, 18:14"), as
    /// the Moderation Center shows it.
    #[must_use]
    pub fn medium_date_time(&self, local: DateTime) -> String {
        self.write(local, "%F %R", |f, at| f.medium_time.format(at).to_string())
    }

    /// The label of `local` seen on `today`.
    #[must_use]
    pub fn time_label(&self, local: DateTime, today: Date) -> TimeLabel {
        let (clock, date) = (self.clock(local), local.date());
        if date == today {
            return TimeLabel::Today(clock);
        }
        if today.yesterday().is_ok_and(|y| y == date) {
            return TimeLabel::Yesterday(clock);
        }
        TimeLabel::Other(format!("{} {clock}", self.date(date)))
    }

    /// The label of a message sent at `hour:minute`, `days` days before
    /// `today` (the sample chat of the settings).
    #[must_use]
    pub fn sample(&self, days: i32, hour: i8, minute: i8, today: Date) -> TimeLabel {
        let day = today.saturating_sub(jiff::Span::new().days(days));
        self.time_label(day.at(hour, minute, 0, 0), today)
    }

    /// The clock time at `unix_ms` in `tz`, and its date unless that is
    /// today (the end of a mute).
    #[must_use]
    pub fn time_and_day(&self, unix_ms: i64, tz: &TimeZone) -> Option<(String, Option<String>)> {
        let local = tz.to_datetime(Timestamp::from_millisecond(unix_ms).ok()?);
        let date = local.date();
        let shown = (date != today(tz)).then(|| self.date(date));
        Some((self.clock(local), shown))
    }

    /// The date written out ("14 December 2026"), as a day divider shows it.
    #[must_use]
    pub fn long_date(&self, date: Date) -> String {
        let at = date.to_datetime(jiff::civil::Time::midnight());
        self.styled(at, TimestampStyle::LongDate)
    }

    /// The word for the day of `date` seen on `today`, if it has one.
    #[must_use]
    pub fn day_label(&self, date: Date, today: Date) -> Option<DayLabel> {
        if date == today {
            return Some(DayLabel::Today);
        }
        let yesterday = today.yesterday().is_ok_and(|y| y == date);
        yesterday.then_some(DayLabel::Yesterday)
    }

    /// The weekday, day and month of `date`, with the year when it is not
    /// `today`'s.
    #[must_use]
    pub fn short_day(&self, date: Date, today: Date) -> String {
        let at = date.to_datetime(jiff::civil::Time::midnight());
        if date.year() == today.year() {
            return self.write(at, "%a %-d %b", |f, at| f.short_day.format(at).to_string());
        }
        self.write(at, "%a %-d %b %Y", |f, at| {
            f.short_day_year.format(at).to_string()
        })
    }

    /// The date with its month by name ("14 Dec 2026").
    #[must_use]
    pub fn medium_date(&self, date: Date) -> String {
        let at = date.to_datetime(jiff::civil::Time::midnight());
        self.write(at, "%-d %b %Y", |f, at| f.medium.format(at).to_string())
    }

    /// The full date and time a hovered time shows ("Monday, 14 December
    /// 2026 at 18:14").
    #[must_use]
    pub fn full_date_time(&self, local: DateTime) -> String {
        self.styled(local, TimestampStyle::LongDateTime)
    }

    /// `local` as a `<t:unix:style>` in a message writes it. A relative one
    /// needs the time now and is the caller's; here it is the default style.
    #[must_use]
    pub fn styled(&self, local: DateTime, style: TimestampStyle) -> String {
        match style {
            TimestampStyle::ShortTime => self.clock(local),
            TimestampStyle::LongTime => {
                self.write(local, "%T", |f, at| f.seconds.format(&at.time).to_string())
            }
            TimestampStyle::ShortDate => self.date(local.date()),
            TimestampStyle::LongDate => {
                self.write(local, "%F", |f, at| f.written.format(at).to_string())
            }
            TimestampStyle::ShortDateTime | TimestampStyle::Relative => {
                self.write(local, "%F %R", |f, at| {
                    f.written_time.format(at).to_string()
                })
            }
            TimestampStyle::LongDateTime => self.write(local, "%A %F %R", |f, at| {
                f.full_time.format(at).to_string()
            }),
        }
    }

    /// `local` by `f`, or as `plain` says when ICU has no answer.
    fn write(
        &self,
        local: DateTime,
        plain: &str,
        f: impl FnOnce(&Icu, &IcuDateTime<Iso>) -> String,
    ) -> String {
        let written = self.icu.as_ref().zip(icu_time(local));
        written.map_or_else(
            || local.strftime(plain).to_string(),
            |(icu, at)| f(icu, &at),
        )
    }
}

impl Icu {
    fn new(tag: &str, cycle: Option<HourCycle>) -> Option<Self> {
        let locale: Locale = tag.parse().ok()?;
        let mut prefs = DateTimeFormatterPreferences::from(&locale);
        prefs.hour_cycle = cycle.or(prefs.hour_cycle);
        let numeric = YMD::short()
            .with_year_style(YearStyle::Full)
            .with_alignment(Alignment::Column);
        let time = |set: T| NoCalendarFormatter::try_new(prefs, set).ok();
        Some(Self {
            clock: time(T::hm())?,
            seconds: time(T::hms())?,
            numeric: DateTimeFormatter::try_new(prefs, numeric).ok()?,
            written: DateTimeFormatter::try_new(prefs, YMD::long()).ok()?,
            written_time: DateTimeFormatter::try_new(prefs, YMD::long().with_time_hm()).ok()?,
            medium_time: DateTimeFormatter::try_new(prefs, YMD::medium().with_time_hm()).ok()?,
            full: DateTimeFormatter::try_new(prefs, YMDE::long()).ok()?,
            short_day: DateTimeFormatter::try_new(prefs, MDE::medium()).ok()?,
            short_day_year: DateTimeFormatter::try_new(
                prefs,
                YMDE::medium().with_year_style(YearStyle::Full),
            )
            .ok()?,
            medium: DateTimeFormatter::try_new(
                prefs,
                YMD::medium().with_year_style(YearStyle::Full),
            )
            .ok()?,
            full_time: DateTimeFormatter::try_new(prefs, YMDE::long().with_time_hm()).ok()?,
        })
    }
}

/// Whether ICU has formats for `tag`: for a language it does not know it
/// writes months as "M01".
fn known(tag: &str) -> bool {
    let day = |tag: &str| {
        let icu = Icu::new(tag, None)?;
        let at = icu_time(jiff::civil::date(2026, 1, 4).at(0, 0, 0, 0))?;
        Some(icu.full.format(&at).to_string())
    };
    day(tag).is_some_and(|d| Some(d) != day("und"))
}

fn icu_time(local: DateTime) -> Option<IcuDateTime<Iso>> {
    let part = |n: i8| u8::try_from(n).ok();
    Some(IcuDateTime {
        date: IcuDate::try_new_iso(
            i32::from(local.year()),
            part(local.month())?,
            part(local.day())?,
        )
        .ok()?,
        time: IcuTime::try_new(
            part(local.hour())?,
            part(local.minute())?,
            part(local.second())?,
            0,
        )
        .ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    /// Sunday.
    fn at() -> DateTime {
        date(2026, 1, 4).at(18, 4, 9, 0)
    }

    /// The narrow space ICU puts before "PM" as a plain one.
    fn plain(s: &str) -> String {
        s.replace('\u{202f}', " ")
    }

    fn region(tag: &str) -> TimeFormats {
        TimeFormats::new(Some(tag), DateOrder::Region, ClockCycle::Region)
    }

    #[test]
    fn a_short_month_writes_a_date_and_a_date_and_time() {
        let us = region("en-US");
        assert_eq!(us.medium_date(at().date()), "Jan 4, 2026");
        assert_eq!(plain(&us.medium_date_time(at())), "Jan 4, 2026, 6:04 PM");
    }

    #[test]
    fn a_region_writes_its_own_dates_and_clock() {
        for (tag, clock, day, full) in [
            (
                "en-US",
                "6:04 PM",
                "01/04/2026",
                "Sunday, January 4, 2026 at 6:04 PM",
            ),
            (
                "en-GB",
                "18:04",
                "04/01/2026",
                "Sunday, 4 January 2026 at 18:04",
            ),
            (
                "nl-BE",
                "18:04",
                "04/01/2026",
                "zondag 4 januari 2026 om 18:04",
            ),
            (
                "de-DE",
                "18:04",
                "04.01.2026",
                "Sonntag, 4. Januar 2026 um 18:04",
            ),
        ] {
            let f = region(tag);
            assert_eq!(plain(&f.clock(at())), clock, "{tag}");
            assert_eq!(f.date(at().date()), day, "{tag}");
            assert_eq!(plain(&f.full_date_time(at())), full, "{tag}");
        }
    }

    #[test]
    fn a_short_day_names_the_year_only_when_it_is_another() {
        let f = region("en-GB");
        let day = at().date();
        assert_eq!(f.short_day(day, day), "Sun 4 Jan");
        assert_eq!(f.short_day(day, date(2027, 1, 1)), "Sun, 4 Jan 2026");
        assert_eq!(f.medium_date(day), "4 Jan 2026");
        assert_eq!(region("en-US").medium_date(day), "Jan 4, 2026");
    }

    #[test]
    fn a_chosen_order_and_clock_win_over_the_region() {
        let f = |order, clock| TimeFormats::new(Some("nl-BE"), order, clock);
        let us = f(DateOrder::MonthFirst, ClockCycle::Region);
        assert_eq!(us.date(at().date()), "01/04/2026");
        assert_eq!(plain(&us.clock(at())), "6:04 PM", "that region's clock");
        let us = f(DateOrder::MonthFirst, ClockCycle::TwentyFour);
        assert_eq!(us.clock(at()), "18:04");
        assert_eq!(
            f(DateOrder::DayFirst, ClockCycle::Region).date(at().date()),
            "04/01/2026"
        );
        let iso = f(DateOrder::YearFirst, ClockCycle::Region);
        assert_eq!(
            (iso.date(at().date()), iso.clock(at())),
            ("2026-01-04".into(), "18:04".into())
        );
        let nl = f(DateOrder::Region, ClockCycle::Twelve);
        assert_eq!(plain(&nl.clock(at())), "6:04 p.m.");
    }

    /// Edge case: a region ICU does not know, or a tag that is none.
    #[test]
    fn an_unknown_region_writes_as_en_us() {
        for tag in ["xx-YY", "not a tag", ""] {
            assert_eq!(region(tag).date(at().date()), "01/04/2026", "{tag:?}");
        }
        let none = TimeFormats::new(None, DateOrder::Region, ClockCycle::Region);
        assert_eq!(plain(&none.clock(at())), "6:04 PM");
        let bare = TimeFormats { icu: None };
        assert_eq!(bare.full_date_time(at()), "Sunday 2026-01-04 18:04");
    }

    #[test]
    fn labels_follow_the_calendar_day() {
        let f = region("nl-BE");
        let today = date(2026, 3, 1);
        assert_eq!(
            f.time_label(today.at(9, 5, 0, 0), today),
            TimeLabel::Today("09:05".into())
        );
        // The day before the first of a month is yesterday, not "older".
        assert_eq!(
            f.time_label(date(2026, 2, 28).at(23, 59, 0, 0), today),
            TimeLabel::Yesterday("23:59".into())
        );
        assert_eq!(
            f.time_label(date(2026, 2, 27).at(0, 0, 0, 0), today),
            TimeLabel::Other("27/02/2026 00:00".into())
        );
        let sample = |days| f.sample(days, 18, 2, today);
        assert_eq!(sample(0), TimeLabel::Today("18:02".into()));
        assert_eq!(sample(8), TimeLabel::Other("21/02/2026 18:02".into()));
        let word = |day| f.day_label(day, today);
        assert_eq!(word(today), Some(DayLabel::Today));
        assert_eq!(word(date(2026, 2, 28)), Some(DayLabel::Yesterday));
        assert_eq!(word(date(2026, 2, 27)), None);
        assert_eq!(f.long_date(today), "1 maart 2026");
    }

    #[test]
    fn a_message_timestamp_follows_its_style() {
        let f = region("en-GB");
        let s = |style| f.styled(at(), style);
        assert_eq!(s(TimestampStyle::ShortTime), "18:04");
        assert_eq!(s(TimestampStyle::LongTime), "18:04:09");
        assert_eq!(s(TimestampStyle::ShortDate), "04/01/2026");
        assert_eq!(s(TimestampStyle::LongDate), "4 January 2026");
        assert_eq!(s(TimestampStyle::ShortDateTime), "4 January 2026 at 18:04");
        assert_eq!(
            s(TimestampStyle::LongDateTime),
            "Sunday, 4 January 2026 at 18:04"
        );
    }
}
