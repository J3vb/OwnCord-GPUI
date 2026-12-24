//! When a custom status goes, in words.

use gpui::App;
use owncord_viewmodel::ViewModels;

/// The time an end is at, with the date when that is not today.
pub(super) fn when(models: &ViewModels, at: i64, cx: &App) -> String {
    match models.times.read(cx).time_and_day(at, models.tz()) {
        Some((time, None)) => time,
        Some((time, Some(date))) => format!("{date} {time}"),
        None => String::new(),
    }
}
