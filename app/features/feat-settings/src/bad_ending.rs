//! What the settings say about a last run that ended badly (UI-129).

use gpui::{App, SharedString};
use owncord_client::last_run::{Ending, LastRun};
use owncord_services::SupportDesk;
use owncord_ui::{Key, Text, time_text};
use owncord_viewmodel::{TimeFormats, TimeZone, local_time, today};

const fn what(last: &LastRun) -> Key {
    match last.ending {
        Ending::Froze => Key::LastRunFroze,
        Ending::OutOfMemory => Key::LastRunMemory,
        Ending::Crashed | Ending::Unknown => Key::LastRunCrashed,
    }
}

fn when(last: &LastRun, times: &TimeFormats, tz: &TimeZone) -> SharedString {
    local_time(last.seen_ms / 1_000, tz)
        .map(|at| time_text(times.time_label(at, today(tz))))
        .unwrap_or_default()
}

/// The line about the last run in the settings, when it ended badly.
pub(crate) fn line(times: &TimeFormats, tz: &TimeZone, cx: &App) -> Option<SharedString> {
    let desk = SupportDesk::get(cx)?.read(cx);
    let last = desk.bad_ending()?;
    let line = Text::new(Key::LastRunLine)
        .arg("what", Text::new(what(last)).resolve())
        .arg("time", when(last, times, tz));
    Some(line.resolve())
}
