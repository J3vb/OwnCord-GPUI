//! The words of a day divider.

use gpui::SharedString;
use owncord_ui::message_row::{DAY_SEPARATOR, RowLook};
use owncord_ui::{Key, Text};
use owncord_viewmodel::{Date, DayLabel, TimeFormats};

fn day_text(label: DayLabel) -> SharedString {
    match label {
        DayLabel::Today => Text::new(Key::DayToday).resolve(),
        DayLabel::Yesterday => Text::new(Key::DayYesterday).resolve(),
        DayLabel::Other(s) => s.into(),
    }
}

/// The label of the day divider of `date`; the Log looks write the short
/// date after the word for today and yesterday.
pub(super) fn day_line(
    times: &TimeFormats,
    date: Date,
    today: Date,
    look: RowLook,
) -> SharedString {
    let day = times.day_label(date, today);
    if !look.is_log() {
        return day_text(day);
    }
    let short = times.short_day(date, today);
    match day {
        DayLabel::Other(_) => short.into(),
        word => [day_text(word).as_ref(), DAY_SEPARATOR, &short]
            .concat()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use owncord_ui::message_row::RowLook;
    use owncord_viewmodel::{ClockCycle, Date, DateOrder, TimeFormats};

    use super::day_line;

    #[test]
    fn the_log_day_line_writes_the_date_after_today() {
        let times = TimeFormats::new(Some("en-GB"), DateOrder::Region, ClockCycle::Region);
        let date = |day| Date::new(2026, 1, day).unwrap();
        let today = date(4);
        let line = |day, look| day_line(&times, day, today, look);
        assert_eq!(line(today, RowLook::Cosy), "Today");
        assert_eq!(line(today, RowLook::Log), "Today \u{b7} Sun 4 Jan");
        assert_eq!(line(date(2), RowLook::LogTight), "Fri 2 Jan");
    }
}
