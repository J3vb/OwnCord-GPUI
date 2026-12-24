//! What Settings > Diagnostics & logs shows and copies (UI-43): the voice
//! engine's state and a report for asking for help. Both are numbers and
//! fixed words; no name, address, message or device name is in them
//! (LOG-1, DIAG-1).

use serde_json::{Value, json};

use crate::client::ClientHandle;
use crate::connection_test::StageResult;
use crate::event_log::{CallPhase, CallTrouble, Link};
use crate::voice::CallStatus;

/// The newest events a report holds.
const REPORT_EVENTS: usize = 200;

/// What the app knows about itself.
#[derive(Debug, Clone, Copy)]
pub struct AppFacts {
    /// Its version.
    pub version: &'static str,
    /// How long it runs, in seconds.
    pub running_s: u64,
    /// The memory it uses, in MiB, when the system tells.
    pub memory_mib: Option<u64>,
}

fn voice(client: &ClientHandle) -> Value {
    let chosen = client.settings().voice();
    let device = |id: bool| if id { "chosen" } else { "system default" };
    let status = client.call_status().borrow().clone();
    let mut out = json!({
        "call": CallPhase::now(&status),
        "input_device": device(chosen.input.is_some()),
        "output_device": device(chosen.output.is_some()),
    });
    if let (CallStatus::Held { media, .. }, Some(out)) = (status, out.as_object_mut()) {
        out.insert("was_connected".into(), media.was_connected.into());
        out.insert("round_trip_ms".into(), media.rtt_ms.into());
        out.insert("listen_only".into(), media.listen_only.into());
        out.insert("microphone_not_sent".into(), media.mic_not_sent.into());
        out.insert("speaking_now".into(), media.speaking.len().into());
        out.insert("sound_heard".into(), (media.heard > 0).into());
        out.insert(
            "trouble".into(),
            json!(media.error.as_ref().map(CallTrouble::of)),
        );
    }
    out
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// The voice engine's state now, as JSON.
#[must_use]
pub fn voice_state(client: &ClientHandle) -> String {
    pretty(&voice(client))
}

/// The report Copy diagnostics puts on the clipboard, as JSON: the app, the
/// connections, the last connection test, the voice engine and the newest
/// events.
#[must_use]
pub fn report(client: &ClientHandle, app: AppFacts, tests: &[StageResult]) -> String {
    let links: Vec<Link> = client.links().iter().map(|(_, s)| Link::of(s)).collect();
    let events = client.event_log().lines();
    let events: Vec<Value> = events
        .iter()
        .skip(events.len().saturating_sub(REPORT_EVENTS))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    pretty(&json!({
        "app": {
            "version": app.version,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "running_s": app.running_s,
            "memory_mib": app.memory_mib,
        },
        "servers": links,
        "connection_test": tests,
        "voice": voice(client),
        "events": events,
    }))
}
