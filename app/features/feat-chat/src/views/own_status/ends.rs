//! When a custom status goes, in words.

use gpui::{App, SharedString};
use owncord_ui::{Key, Text};
use owncord_viewmodel::ViewModels;

use super::is_midnight;

/// "Clears at 15:30", with the date when that is not today.
pub(super) fn clears_line(
    models: &ViewModels,
    at: i64,
    midnight: i64,
    cx: &App,
) -> Option<SharedString> {
    if is_midnight(at, midnight) {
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

/// The time an end is at, with the date when that is not today.
pub(super) fn when(models: &ViewModels, at: i64, cx: &App) -> String {
    match models.times.read(cx).time_and_day(at, models.tz()) {
        Some((time, None)) => time,
        Some((time, Some(date))) => format!("{date} {time}"),
        None => String::new(),
    }
}
