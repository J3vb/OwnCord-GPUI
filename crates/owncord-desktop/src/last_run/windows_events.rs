//! The Application event log's record of a run, from `wevtutil`'s XML: an
//! "Application Error" (1000) for a crash, an "Application Hang" (1002) for a
//! window closed as not responding. Both name the program and its process
//! id. Only a module's file name is taken: paths hold the user's folder.

use jiff::Timestamp;
use owncord_platform::{crash, system_record::AROUND};
use roxmltree::{Document, Node};

use super::{Ended, Ending};

const CRASH: &str = "1000";
const HANG: &str = "1002";

/// What the event log has on the run.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct WindowsRecord {
    pub ending: Ending,
    pub line: String,
}

/// The record of `run`; the newest comes first in `xml`.
pub(super) fn find(xml: &str, run: Ended<'_>) -> Option<WindowsRecord> {
    // The records come without an element around them. An answer that was
    // cut off loses its last one.
    let whole = xml.rfind("</Event>")? + "</Event>".len();
    let text = format!("<Events>{}</Events>", xml.get(..whole)?);
    let document = Document::parse(&text).ok()?;
    document
        .root_element()
        .children()
        .filter_map(Event::read)
        .find(|event| event.is_of(run))
        .map(|event| event.record())
}

struct Event<'a> {
    crash: bool,
    at: Option<i64>,
    /// Each field with its name; older versions of Windows give none.
    data: Vec<(Option<&'a str>, &'a str)>,
}

impl<'a> Event<'a> {
    fn read(node: Node<'a, 'a>) -> Option<Self> {
        let named = |name: &'static str| {
            node.descendants()
                .find(move |n| n.tag_name().name() == name)
        };
        let crash = match named("EventID")?.text()?.trim() {
            CRASH => true,
            HANG => false,
            _ => return None,
        };
        let at = named("TimeCreated")
            .and_then(|n| n.attribute("SystemTime"))
            .and_then(|at| at.parse::<Timestamp>().ok())
            .map(Timestamp::as_second);
        let data = named("EventData")?
            .children()
            .filter(|n| n.tag_name().name() == "Data")
            .map(|n| (n.attribute("Name"), n.text().unwrap_or_default().trim()))
            .collect();
        Some(Self { crash, at, data })
    }

    /// A field by its name, or by its place when the record has no names.
    fn field(&self, name: &str, place: usize) -> &'a str {
        let named = self.data.iter().any(|(name, _)| name.is_some());
        let field = if named {
            let is_it = |n: &Option<&str>| n.is_some_and(|n| n.eq_ignore_ascii_case(name));
            self.data.iter().find(|(n, _)| is_it(n))
        } else {
            self.data.get(place)
        };
        field.map(|(_, value)| *value).unwrap_or_default()
    }

    fn is_of(&self, run: Ended<'_>) -> bool {
        let pid = self.field("ProcessId", if self.crash { 8 } else { 2 });
        // Hexadecimal, with 0x before it in the newer records.
        let pid = u32::from_str_radix(pid.trim_start_matches("0x"), 16);
        // A frozen window may stand there for a while before it is closed.
        let around = run.seen - AROUND..=run.seen + 3 * AROUND;
        pid == Ok(run.pid)
            && !run.program.is_empty()
            && self.field("AppName", 0).eq_ignore_ascii_case(run.program)
            && self.at.is_some_and(|at| around.contains(&at))
    }

    fn record(&self) -> WindowsRecord {
        if !self.crash {
            return WindowsRecord {
                ending: Ending::Froze,
                line: "Windows closed it: it did not respond any more".into(),
            };
        }
        let code = self.field("ExceptionCode", 6).trim_start_matches("0x");
        let name = u32::from_str_radix(code, 16).map_or("", crash::name);
        WindowsRecord {
            ending: Ending::Crashed,
            line: format!(
                "Windows recorded a crash: code 0x{} {name} in {} {} at {}",
                file_name(code),
                file_name(self.field("ModuleName", 3)),
                file_name(self.field("ModuleVersion", 4)),
                file_name(self.field("FaultingOffset", 7)),
            ),
        }
    }
}

/// The last part of a path.
fn file_name(value: &str) -> &str {
    value.rsplit(['\\', '/']).next().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMED: &str = r"<Event xmlns='x'><System><Provider Name='Application Error'/><EventID>1000</EventID><TimeCreated SystemTime='2026-11-03T18:51:36.1234567Z'/><Computer>DESKTOP-SECRET</Computer></System><EventData><Data Name='AppName'>owncord-native.exe</Data><Data Name='ModuleName'>C:\Users\jdoe\nvwgf2umx.dll</Data><Data Name='ModuleVersion'>32.0.15</Data><Data Name='ExceptionCode'>c0000005</Data><Data Name='FaultingOffset'>0x1a2b</Data><Data Name='ProcessId'>0x2c18</Data><Data Name='AppPath'>C:\Users\jdoe\owncord-native.exe</Data><Data Name='Empty'/></EventData></Event>";
    const BY_PLACE: &str = r"<Event xmlns='x'><System><EventID Qualifiers='0'>1000</EventID><TimeCreated SystemTime='2026-11-03T18:51:36.000Z'/></System><EventData><Data>owncord-native.exe</Data><Data>1</Data><Data>6</Data><Data>ucrtbase.dll</Data><Data>10.0</Data><Data>8</Data><Data>c0000409</Data><Data>728</Data><Data>2c18</Data></EventData></Event>";
    const HUNG: &str = r"<Event xmlns='x'><System><EventID>1002</EventID><TimeCreated SystemTime='2026-11-03T18:53:10.5Z'/></System><EventData><Data>OwnCord-Native.exe</Data><Data>2.8</Data><Data>2c18</Data></EventData></Event>";
    const OTHER: &str = r"<Event xmlns='x'><System><EventID>1000</EventID><TimeCreated SystemTime='2026-11-03T18:51:30Z'/></System><EventData><Data Name='AppName'>other.exe</Data><Data Name='ProcessId'>0x2c18</Data><Data Name='ExceptionCode'>80000003</Data></EventData></Event>";

    const RUN: Ended<'_> = Ended {
        pid: 0x2c18,
        // 2026-11-03 18:51:30 UTC.
        seen: 1_793_731_890,
        program: "owncord-native.exe",
    };

    #[test]
    fn a_crash_and_a_hang_are_told_without_paths_or_names() {
        let line = find(&format!("{OTHER}\r\n{NAMED}"), RUN).unwrap().line;
        assert_eq!(
            line,
            "Windows recorded a crash: code 0xc0000005 ACCESS_VIOLATION in nvwgf2umx.dll 32.0.15 at 0x1a2b"
        );
        let line = find(BY_PLACE, RUN).unwrap().line;
        assert!(
            line.contains("FAST_FAIL in ucrtbase.dll 10.0 at 728"),
            "{line}"
        );
        assert_eq!(find(HUNG, RUN).unwrap().ending, Ending::Froze);
    }

    #[test]
    fn a_record_of_another_program_process_or_time_is_not_ours() {
        assert_eq!(find(OTHER, RUN), None);
        assert_eq!(find(NAMED, Ended { pid: 1, ..RUN }), None);
        assert_eq!(
            find(
                NAMED,
                Ended {
                    seen: RUN.seen - 604_800,
                    ..RUN
                }
            ),
            None
        );
        assert_eq!(find(NAMED, Ended { program: "", ..RUN }), None);
        // Cut off in the middle, or no XML at all.
        assert!(find(&format!("{NAMED}<Event xmlns='x'><Sys"), RUN).is_some());
        assert_eq!(find("garbage", RUN), None);
        assert_eq!(find("", RUN), None);
    }
}
