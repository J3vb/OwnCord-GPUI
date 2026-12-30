//! The diagnostic event log: a short, rolling record of what the client went
//! through (connections, calls, devices, freezes), kept on this computer for
//! a report. Its switch is `logs.events`; off stops it and deletes it.
//!
//! An event is numbers and fixed words by type, so no name, message or
//! address can get into it. The caps follow J3vb/OwnCord
//! `Client/src/lib/diagnostics/eventLog.ts` (AGPL-3.0).

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use owncord_persist::RollingLog;
use owncord_voice_api::{DeviceKind, DeviceStatus, EngineState, VoiceError};
use serde::Serialize;

use crate::connection_test::{StageDetail, StageStatus, TestStage};
use crate::voice::CallStatus;

mod camera;
mod link;

pub use camera::{CameraNow, Encoder, Limitation, Track};
pub use link::{Link, LinkWhy};

/// Events kept in memory.
const KEPT: usize = 2_000;
/// Events of one kind recorded per [`WINDOW`]; the rest are only counted, so
/// a burst does not push out how it began.
const PER_KIND: u32 = 30;
const WINDOW: Duration = Duration::from_secs(60);
/// The files: the one in use and the one before it.
const FILES: usize = 2;
const FILE_BYTES: u64 = 512 * 1024;
/// Lines waiting for the disk; more are left out of the file only.
const QUEUE: usize = 256;

/// How a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CallPhase {
    /// Asked for.
    Joining,
    /// The engine connects.
    Connecting,
    /// Connected; the media key is still being agreed.
    Connected,
    /// Connected and encrypted end to end.
    Secured,
    /// The media connection was lost and is tried again.
    Reconnecting,
    /// The engine left the room.
    Disconnected,
    /// No call.
    Left,
}

impl CallPhase {
    /// The phase of the client's one call.
    #[must_use]
    pub fn now(status: &CallStatus) -> Self {
        match status {
            CallStatus::Idle => Self::Left,
            CallStatus::Joining { .. } => Self::Joining,
            CallStatus::Held { media, .. } => Self::of(media.state.as_ref()),
        }
    }

    /// The phase the engine's `state` is.
    #[must_use]
    pub fn of(state: Option<&EngineState>) -> Self {
        match state {
            Some(EngineState::Connected { secured: true }) => Self::Secured,
            Some(EngineState::Connected { .. }) => Self::Connected,
            Some(EngineState::Reconnecting) => Self::Reconnecting,
            Some(EngineState::Disconnected(_)) => Self::Disconnected,
            _ => Self::Connecting,
        }
    }
}

/// What went wrong in a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CallTrouble {
    /// The room could not be joined or kept.
    Connect,
    /// Encryption.
    Encryption,
    /// The microphone could not be sent.
    Microphone,
    /// Held on another device.
    Elsewhere,
    /// Anything else.
    Other,
}

impl CallTrouble {
    /// The kind of `error`.
    #[must_use]
    pub fn of(error: &VoiceError) -> Self {
        match error {
            VoiceError::Connect => Self::Connect,
            VoiceError::E2ee(_) | VoiceError::HolderRefused(_) => Self::Encryption,
            VoiceError::Microphone => Self::Microphone,
            VoiceError::HeldElsewhere => Self::Elsewhere,
            _ => Self::Other,
        }
    }
}

/// A device class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    /// Microphone.
    Input,
    /// Speakers.
    Output,
    /// Another class.
    Other,
}

/// How a device class does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceNow {
    /// It works again.
    Working,
    /// Another one took over.
    Switched,
    /// There is none.
    Missing,
    /// None can be used.
    Failed,
    /// The system keeps them away from the app.
    Refused,
}

/// One event. Fields are numbers and words of this module only.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "code")]
#[non_exhaustive]
pub enum Event {
    /// The app started.
    #[serde(rename = "app.started")]
    Started {
        /// The app's version.
        version: &'static str,
        /// The system.
        os: &'static str,
    },
    /// The app quits on purpose.
    #[serde(rename = "app.quit")]
    Quit,
    /// The main window became the active one, or stopped being it.
    #[serde(rename = "app.window")]
    Window {
        /// It is active.
        active: bool,
    },
    /// The computer slept.
    #[serde(rename = "app.resumed")]
    Resumed {
        /// For about how long.
        asleep_ms: u64,
    },
    /// The window did not answer for a while.
    #[serde(rename = "app.froze")]
    Froze {
        /// For how long.
        ms: u64,
    },
    /// The memory in use.
    #[serde(rename = "app.memory")]
    Memory {
        /// In MiB.
        mib: u64,
    },
    /// A session's connection changed. The number tells sessions of this run
    /// apart and names nothing.
    #[serde(rename = "server.link")]
    Server {
        /// The session's number in this run.
        session: u64,
        /// How it is now.
        link: Link,
        /// Why it is not live, when that is known.
        #[serde(skip_serializing_if = "Option::is_none")]
        why: Option<LinkWhy>,
        /// The code the server closed it with.
        #[serde(skip_serializing_if = "Option::is_none")]
        close_code: Option<u16>,
    },
    /// The call changed.
    #[serde(rename = "voice.call")]
    Call {
        /// How it is now.
        phase: CallPhase,
    },
    /// Something went wrong in the call.
    #[serde(rename = "voice.trouble")]
    Trouble {
        /// What.
        what: CallTrouble,
    },
    /// A device class changed how it does.
    #[serde(rename = "voice.device")]
    Device {
        /// Which.
        kind: Device,
        /// How it does now.
        now: DeviceNow,
    },
    /// The camera is on and watched, and sends no pictures.
    #[serde(rename = "camera.stalled")]
    CameraStalled(CameraNow),
    /// It sends pictures again.
    #[serde(rename = "camera.resumed")]
    CameraResumed {
        /// How it is sent.
        #[serde(flatten)]
        now: CameraNow,
        /// For how long it sent none.
        gap_ms: u64,
    },
    /// It is sent in more or fewer sizes than before.
    #[serde(rename = "track.layers_changed")]
    CameraLayers {
        /// Which track, as in the current client's log.
        source: Track,
        /// In how many; `0`: nobody watches.
        active_layers: u32,
    },
    /// A step of the connection test ended.
    #[serde(rename = "test.step")]
    Test {
        /// The step.
        stage: TestStage,
        /// How it went.
        status: StageStatus,
        /// What it found.
        detail: StageDetail,
    },
    /// Events of one kind were left out.
    #[serde(rename = "events.dropped")]
    Dropped {
        /// How many.
        count: u32,
    },
}

impl Event {
    /// A device report as an event.
    #[must_use]
    pub fn device(kind: DeviceKind, status: DeviceStatus) -> Self {
        Self::Device {
            kind: match kind {
                DeviceKind::AudioInput => Device::Input,
                DeviceKind::AudioOutput => Device::Output,
                _ => Device::Other,
            },
            now: match status {
                DeviceStatus::Working => DeviceNow::Working,
                DeviceStatus::Switched => DeviceNow::Switched,
                DeviceStatus::Missing => DeviceNow::Missing,
                DeviceStatus::Refused => DeviceNow::Refused,
                _ => DeviceNow::Failed,
            },
        }
    }
}

#[derive(Serialize)]
struct Stamped {
    t: i64,
    #[serde(flatten)]
    event: Event,
}

struct Rate {
    since: Instant,
    seen: u32,
}

enum Disk {
    /// A line of the given period between two clears.
    Line(u64, String),
    /// Makes the writer look at the count of clears.
    Clear,
    /// The same; answered with whether the last clear deleted everything.
    ClearNow(SyncSender<bool>),
    /// Answered once everything before it is written.
    Flush(SyncSender<()>),
}

#[derive(Default)]
struct State {
    on: bool,
    lines: VecDeque<String>,
    rates: HashMap<std::mem::Discriminant<Event>, Rate>,
    /// Loaded files are deleted once, when the switch turns out to be off.
    settled: bool,
}

/// The log. Recording never waits: the disk has its own thread.
pub struct EventLog {
    state: Mutex<State>,
    disk: Option<SyncSender<Disk>>,
    /// How often the log was cleared. The writer empties the files when it
    /// changed and drops the lines from before.
    clears: Arc<AtomicU64>,
}

impl std::fmt::Debug for EventLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventLog").finish_non_exhaustive()
    }
}

impl EventLog {
    /// The log with its files in `dir`, or in memory only. It is off until
    /// [`Self::set_on`].
    #[must_use]
    pub fn new(dir: Option<&Path>) -> Self {
        let file = dir.and_then(|dir| {
            RollingLog::open(dir, "events", FILES, FILE_BYTES)
                .map_err(|e| tracing::warn!(error = %e, "the event log is not kept on disk"))
                .ok()
        });
        let clears = Arc::new(AtomicU64::new(0));
        let seen = Arc::clone(&clears);
        let disk = file.and_then(|file| {
            let (tx, rx) = sync_channel(QUEUE);
            std::thread::Builder::new()
                .name("oc-events".into())
                .spawn(move || write_out(file, &rx, &seen))
                .map_err(|e| tracing::warn!(error = %e, "the event log is not kept on disk"))
                .ok()
                .map(|_| tx)
        });
        Self {
            state: Mutex::default(),
            disk,
            clears,
        }
    }

    /// Follows the switch. Off forgets every event, on disk too.
    pub fn set_on(&self, on: bool) {
        let mut state = self.lock();
        if state.settled && state.on == on {
            return;
        }
        state.on = on;
        state.settled = true;
        if !on {
            state.lines.clear();
            state.rates.clear();
            self.clears.fetch_add(1, Ordering::Release);
            if let Some(disk) = &self.disk {
                // Only wakes the writer; a full queue wakes it as well.
                let _ = disk.try_send(Disk::Clear);
            }
        }
    }

    /// Forgets every event, on disk too, and goes on. Returns whether the
    /// files went; waits for that at most `wait`.
    pub fn clear(&self, wait: Duration) -> bool {
        let (tx, rx) = sync_channel(1);
        {
            let mut state = self.lock();
            state.lines.clear();
            state.rates.clear();
            self.clears.fetch_add(1, Ordering::Release);
        }
        let Some(disk) = &self.disk else {
            return true;
        };
        disk.try_send(Disk::ClearNow(tx)).is_ok() && rx.recv_timeout(wait).unwrap_or(false)
    }

    /// Records `event` now.
    pub fn record(&self, event: Event) {
        self.record_at(
            event,
            jiff::Timestamp::now().as_millisecond(),
            Instant::now(),
        );
    }

    fn record_at(&self, event: Event, t: i64, now: Instant) {
        let mut state = self.lock();
        if !state.on {
            return;
        }
        let rate = state
            .rates
            .entry(std::mem::discriminant(&event))
            .or_insert(Rate {
                since: now,
                seen: 0,
            });
        let mut left_out = 0;
        if now.saturating_duration_since(rate.since) >= WINDOW {
            left_out = rate.seen.saturating_sub(PER_KIND);
            *rate = Rate {
                since: now,
                seen: 0,
            };
        }
        rate.seen = rate.seen.saturating_add(1);
        let take = rate.seen <= PER_KIND;
        if left_out > 0 {
            self.store(&mut state, Event::Dropped { count: left_out }, t);
        }
        if take {
            self.store(&mut state, event, t);
        }
    }

    fn store(&self, state: &mut State, event: Event, t: i64) {
        let Ok(line) = serde_json::to_string(&Stamped { t, event }) else {
            return;
        };
        if let Some(disk) = &self.disk {
            let _ = disk.try_send(Disk::Line(
                self.clears.load(Ordering::Acquire),
                line.clone(),
            ));
        }
        if state.lines.len() >= KEPT {
            state.lines.pop_front();
        }
        state.lines.push_back(line);
    }

    /// This run's events, one JSON object each, oldest first.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.lock().lines.iter().cloned().collect()
    }

    /// Waits, at most `wait`, until what was recorded is on disk (the app
    /// quits).
    pub fn flush(&self, wait: Duration) {
        let (tx, rx) = sync_channel(1);
        if let Some(disk) = &self.disk
            && disk.try_send(Disk::Flush(tx)).is_ok()
        {
            let _ = rx.recv_timeout(wait);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn write_out(mut file: RollingLog, rx: &Receiver<Disk>, clears: &AtomicU64) {
    let mut cleared = 0;
    let mut went = true;
    while let Ok(what) = rx.recv() {
        let now = clears.load(Ordering::Acquire);
        if now != cleared {
            cleared = now;
            let done = file.clear();
            went = done.is_ok();
            if let Err(e) = done {
                tracing::warn!(error = %e, "the event log could not be deleted");
            }
        }
        let done = match what {
            Disk::Line(at, line) if at == cleared => file.write_all(format!("{line}\n").as_bytes()),
            Disk::Line(..) | Disk::Clear => Ok(()),
            Disk::ClearNow(done) => {
                let _ = done.try_send(went);
                Ok(())
            }
            Disk::Flush(done) => {
                let _ = done.try_send(());
                Ok(())
            }
        };
        if let Err(e) = done {
            tracing::warn!(error = %e, "the event log could not be written");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_core::{AttemptId, ConnectionState};

    fn on() -> EventLog {
        let log = EventLog::new(None);
        log.set_on(true);
        log
    }

    #[test]
    fn an_event_is_one_line_of_json() {
        let log = on();
        let up = ConnectionState::Connected {
            attempt: AttemptId(1),
            restart_at: None,
        };
        log.record_at(Event::server(2, &up, None), 1_000, Instant::now());
        log.record_at(Event::Quit, 2_000, Instant::now());
        assert_eq!(
            log.lines(),
            [
                r#"{"t":1000,"code":"server.link","session":2,"link":"connected"}"#,
                r#"{"t":2000,"code":"app.quit"}"#,
            ]
        );
    }

    #[test]
    fn a_burst_is_cut_short_and_counted() {
        let log = on();
        let start = Instant::now();
        let window = Event::Window { active: true };
        for _ in 0..PER_KIND + 12 {
            log.record_at(window, 0, start);
        }
        log.record_at(Event::Quit, 0, start);
        let count = |log: &EventLog| u32::try_from(log.lines().len()).unwrap();
        assert_eq!(count(&log), PER_KIND + 1, "another kind is still taken");
        log.record_at(window, 0, start + WINDOW);
        assert_eq!(count(&log), PER_KIND + 3);
        assert!(log.lines().iter().any(|l| l.contains(r#""count":12"#)));
    }

    // Edge case: the disk hangs with a full queue. The switch does not wait
    // for it, and what was waiting is not written after the files are empty.
    #[test]
    fn off_does_not_wait_for_a_slow_disk() {
        let dir = std::env::temp_dir().join(format!("oc-events-slow-{}", std::process::id()));
        let (tx, rx) = sync_channel(2);
        let log = EventLog {
            state: Mutex::default(),
            disk: Some(tx),
            clears: Arc::default(),
        };
        log.set_on(true);
        for _ in 0..5 {
            log.record(Event::Quit);
        }
        log.set_on(false);
        log.set_on(true);
        let clears = Arc::clone(&log.clears);
        drop(log);
        let mut file = RollingLog::open(&dir, "events", FILES, FILE_BYTES).unwrap();
        file.write_all(b"from before\n").unwrap();
        write_out(file, &rx, &clears);
        assert_eq!(std::fs::metadata(dir.join("events.log")).unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Edge case: a clear while the log is on leaves it on, and one that the
    // disk does not take says so.
    #[test]
    fn a_clear_empties_the_file_and_goes_on() {
        let dir = std::env::temp_dir().join(format!("oc-events-clear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wait = Duration::from_secs(10);
        let log = EventLog::new(Some(&dir));
        log.set_on(true);
        log.record(Event::Window { active: true });
        assert!(log.clear(wait));
        assert!(log.lines().is_empty());
        log.record(Event::Quit);
        log.flush(wait);
        let text = std::fs::read_to_string(dir.join("events.log")).unwrap();
        assert!(text.contains("app.quit") && !text.contains("app.window"));
        drop(log);
        let _ = std::fs::remove_dir_all(&dir);

        assert!(on().clear(wait), "nothing on disk");
        let (tx, _rx) = sync_channel(1);
        let stuck = EventLog {
            state: Mutex::default(),
            disk: Some(tx),
            clears: Arc::default(),
        };
        assert!(!stuck.clear(Duration::from_millis(1)));
    }

    #[test]
    fn off_deletes_what_was_kept_also_from_an_earlier_run() {
        let dir = std::env::temp_dir().join(format!("oc-events-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("events.log");
        std::fs::write(&file, "from before\n").unwrap();
        let wait = Duration::from_secs(10);
        let log = EventLog::new(Some(&dir));
        log.set_on(true);
        log.record(Event::Quit);
        log.flush(wait);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("from before") && text.contains("app.quit"));
        log.set_on(false);
        log.flush(wait);
        assert_eq!(std::fs::metadata(&file).unwrap().len(), 0);
        assert!(log.lines().is_empty());
        log.record(Event::Quit);
        assert!(log.lines().is_empty(), "nothing is recorded while off");
        log.set_on(true);
        log.record(Event::Window { active: true });
        log.set_on(false);
        log.set_on(true);
        log.record(Event::Quit);
        log.flush(wait);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("app.quit") && !text.contains("app.window"));
        drop(log);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
