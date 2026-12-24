//! What Settings > Diagnostics & logs shows and copies (UI-43): the voice
//! engine's state and a report for asking for help. Both are numbers and
//! fixed words; no name, address, message or device name is in them
//! (LOG-1, DIAG-1).

use std::sync::atomic::Ordering;

use owncord_core::{ConnectionState, DropCause};
use owncord_proto::{PROTOCOL_EPOCH, SessionId};
use serde::Serialize;
use serde_json::{Value, json};

use crate::client::ClientHandle;
use crate::connection_test::StageResult;
use crate::event_log::{CallPhase, CallTrouble, Link, LinkWhy};
use crate::platform::System;
use crate::profiles::ProfileStore;
use crate::voice::CallStatus;

/// The newest events a report holds.
const REPORT_EVENTS: usize = 200;

/// What the app knows about itself and the computer it runs on.
#[derive(Debug, Clone)]
pub struct AppFacts {
    /// Its version.
    pub version: &'static str,
    /// How long it runs, in seconds.
    pub running_s: u64,
    /// The memory it uses, in MiB, when the system tells.
    pub memory_mib: Option<u64>,
    /// The system.
    pub system: System,
    /// What the main window is drawn with, once it opened.
    pub drawing: Option<Drawing>,
}

/// What a window is drawn with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Drawing {
    /// How many pixels of the screen one of the window is.
    pub scale: f32,
    /// The graphics card, when the system tells.
    pub card: Option<Card>,
}

/// A graphics card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Card {
    /// Its name.
    pub name: String,
    /// Its driver, with the version.
    pub driver: String,
    /// No card: the processor draws.
    pub by_processor: bool,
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

impl ClientHandle {
    /// Why `session`'s connection was lost the last time.
    #[must_use]
    pub fn last_drop(&self, session: SessionId) -> Option<DropCause> {
        self.session(session).ok()?.counters().last_drop()
    }
}

/// How a session's connection is, why it was lost the last time and what it
/// went through, in numbers. `epoch` is the protocol its server speaks.
fn server(
    client: &ClientHandle,
    id: SessionId,
    state: &ConnectionState,
    epoch: Option<u32>,
) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("link".into(), json!(Link::of(state)));
    out.insert("protocol_epoch".into(), json!(epoch));
    if let Ok(session) = client.session(id) {
        let c = session.counters();
        let lost_by = c.last_drop().map(LinkWhy::dropped);
        out.insert("last_lost_by".into(), json!(lost_by));
        for (name, count) in [
            ("attempts", &c.attempts),
            ("lost", &c.drops),
            ("wakes", &c.wake_dials),
            ("frames_applied", &c.applied),
            ("frames_twice", &c.duplicates),
            ("frames_missing", &c.cseq_gaps),
            ("frames_unreadable", &c.decode_failures),
            ("frames_unknown", &c.unknown_types),
            ("reader_full", &c.reader_overflows),
            ("voice_signals_dropped", &c.voice_dropped),
            ("voice_frames_refused", &c.voice_frames_refused),
            ("voice_frames_unsent", &c.voice_frames_unsent),
        ] {
            out.insert(name.into(), count.load(Ordering::Relaxed).into());
        }
    }
    out.into()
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
/// system, the connections, the last connection test, the voice engine and
/// the newest events. `saved` knows which protocol a server speaks.
#[must_use]
pub fn report(
    client: &ClientHandle,
    app: &AppFacts,
    saved: &ProfileStore,
    tests: &[StageResult],
) -> String {
    let saved = saved.list();
    let servers: Vec<Value> = (client.links().iter())
        .map(|(id, host, state)| {
            let saved = saved.iter().find(|s| s.key == *host);
            let epoch = saved.and_then(|s| s.epoch).map(|(epoch, _)| epoch);
            server(client, *id, state, epoch)
        })
        .collect();
    let events = client.event_log().lines();
    let events: Vec<Value> = events
        .iter()
        .skip(events.len().saturating_sub(REPORT_EVENTS))
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    pretty(&json!({
        "app": {
            "version": app.version,
            "protocol_epoch": PROTOCOL_EPOCH,
            "running_s": app.running_s,
            "memory_mib": app.memory_mib,
        },
        "system": {
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "version": app.system.version,
            "desktop": app.system.desktop,
            "window_system": app.system.window_system,
        },
        "drawing": app.drawing,
        "servers": servers,
        "connection_test": tests,
        "voice": voice(client),
        "events": events,
    }))
}
