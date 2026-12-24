//! When a custom status goes away, in words: the status menu and the own
//! profile say it the same way.

use gpui::{App, SharedString};
use owncord_viewmodel::{TimeZone, ViewModels, until_tomorrow};

use crate::{Key, Text};

/// How far from midnight an end may be and still be "Today": the change waits
/// for its turn before the server counts.
const MIDNIGHT_SLACK: i64 = 90_000;
const DAY: i64 = 86_400_000;

/// Whether `at` is the end of the day that ends at `midnight`.
pub fn is_midnight(at: i64, midnight: i64) -> bool {
    (at - midnight).abs() <= MIDNIGHT_SLACK
}

/// The coming local midnight, Unix ms.
pub fn midnight(now: i64, tz: &TimeZone) -> i64 {
    now + i64::try_from(until_tomorrow(tz).as_millis()).unwrap_or(DAY)
}

/// "Clears at 15:30", with the date when that is not today; nothing for a
/// status that stays or is gone at `now`.
pub fn status_clears(
    models: &ViewModels,
    until: Option<i64>,
    now: i64,
    cx: &App,
) -> Option<SharedString> {
    let at = until.filter(|at| *at > now)?;
    if is_midnight(at, midnight(now, models.tz())) {
        return Some(Text::new(Key::StatusClearsToday).resolve());
    }
    let (time, date) = models.times.read(cx).time_and_day(at, models.tz())?;
    Some(match date {
        None => Text::new(Key::StatusClearsAt).arg("time", time).resolve(),
        Some(date) => Text::new(Key::StatusClearsOn)
            .arg("date", date)
            .arg("time", time)
            .resolve(),
    })
}
