//! Whether the last run came to its end (UI-129, D-353). The run in progress
//! has a small file; a normal end deletes it, so one that is still there at
//! the next start tells of a run that did not get that far. What the system
//! recorded about it says whether that was a crash, a freeze or only the
//! computer being switched off.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/exit_watch.rs`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use owncord_desktop::last_run::{Ended, read_record};
use owncord_persist::{read_capped, write_atomic_unsynced};
use owncord_platform::crash::CrashNote;
use owncord_platform::process::memory_mib;
use owncord_platform::system_record::SystemRecord;
use serde::{Deserialize, Serialize};

pub use owncord_desktop::last_run::Ending;

/// How often a run says that it is still there. The system's records are
/// matched within minutes.
pub const SIGN_EVERY: Duration = Duration::from_secs(60);

const RUN_FILE: &str = "run.json";
const CRASH_FILE: &str = "crash.txt";
/// Both files are far below this.
const MAX_BYTES: u64 = 16 * 1024;

/// The file of a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Run {
    version: String,
    pid: u32,
    started_ms: i64,
    seen_ms: i64,
    memory_mib: Option<u64>,
    frozen: bool,
    panic: Option<String>,
    /// The calls it came through.
    stack: Option<String>,
}

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX))
}

/// The run in progress. Clones are the same run.
#[derive(Debug, Clone)]
pub struct RunWatch(Arc<Watch>);

#[derive(Debug)]
struct Watch {
    file: PathBuf,
    /// `None` once the run came to its end.
    run: Mutex<Option<Run>>,
    /// Held for as long as the run.
    _crashes: Option<CrashNote>,
}

impl RunWatch {
    /// Starts the watch in `dir`, the log folder, for a run of `version`.
    /// Also gives the last run when it did not come to its end.
    #[must_use]
    pub fn start(dir: &Path, version: &str) -> (Self, Option<LeftRun>) {
        let (file, crash_file) = (dir.join(RUN_FILE), dir.join(CRASH_FILE));
        let crash = read_capped(&crash_file, MAX_BYTES).ok().flatten();
        let crash = crash.map(|b| String::from_utf8_lossy(&b).trim().to_owned());
        let crash = crash.filter(|c| !c.is_empty());
        let left = read_capped(&file, MAX_BYTES).ok().flatten();
        let left: Option<Run> = left.map(|b| serde_json::from_slice(&b).unwrap_or_default());
        if let (None, Some(crash)) = (&left, &crash) {
            // Closed by the user, and it fell over on the way out.
            tracing::warn!(%crash, "the last run crashed while it closed");
        }
        let crashes = CrashNote::install(&crash_file)
            .map_err(|e| tracing::warn!(error = %e, "a native crash is not noted"))
            .ok();
        let now = now_ms();
        let run = Run {
            version: version.into(),
            pid: std::process::id(),
            started_ms: now,
            seen_ms: now,
            ..Run::default()
        };
        let watch = Self(Arc::new(Watch {
            file,
            run: Mutex::new(None),
            _crashes: crashes,
        }));
        watch.write(&run);
        *watch.lock() = Some(run);
        (watch, left.map(|run| LeftRun { run, crash }))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Run>> {
        self.0.run.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, run: &Run) {
        let bytes = serde_json::to_vec(run).unwrap_or_default();
        // It has to outlive the process, not the power (D-561).
        if let Err(e) = write_atomic_unsynced(&self.0.file, &bytes) {
            tracing::debug!(error = %e, "the run's file was not written");
        }
    }

    /// The run is still there; `frozen` when its window does not answer.
    /// Blocks on the disk.
    pub fn sign_of_life(&self, frozen: bool) {
        if let Some(run) = self.lock().as_mut() {
            run.seen_ms = now_ms();
            run.memory_mib = memory_mib().or(run.memory_mib);
            run.frozen = frozen;
            self.write(run);
        }
    }

    /// The app's main thread panicked: `why` without a value of the user's,
    /// and the calls it came through. It may hold the lock itself, so this
    /// does not wait for it.
    pub fn panicked(&self, why: &str, stack: &str) {
        if let Ok(mut run) = self.0.run.try_lock()
            && let Some(run) = run.as_mut()
        {
            run.seen_ms = now_ms();
            run.panic = Some(why.chars().take(500).collect());
            run.stack = Some(stack.chars().take(4_000).collect());
            self.write(run);
        }
    }

    /// The user closes the app, or it ends by itself in good order.
    pub fn ended(&self) {
        // Under the lock: a sign of life must not write it again.
        let mut run = self.lock();
        if run.take().is_some()
            && let Err(e) = std::fs::remove_file(&self.0.file)
        {
            tracing::warn!(error = %e, "the run's file was not deleted");
        }
    }
}

/// A run that did not come to its end.
#[derive(Debug)]
pub struct LeftRun {
    run: Run,
    crash: Option<String>,
}

/// How the last run ended, for the notice and a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LastRun {
    /// Its version.
    pub version: String,
    /// When it started, Unix milliseconds.
    pub started_ms: i64,
    /// Its last sign of life, Unix milliseconds.
    pub seen_ms: i64,
    /// The memory it used then, in MiB.
    pub memory_mib: Option<u64>,
    /// How it ended.
    pub ending: Ending,
    /// What is known about it: numbers, and programs by their file name.
    pub found: Vec<String>,
}

impl LeftRun {
    /// Asks the system what it recorded about the run, and writes that into
    /// the log. Blocking, up to a minute.
    #[must_use]
    pub fn look_up(self) -> LastRun {
        let seen = self.run.seen_ms / 1_000;
        let record = SystemRecord::read(self.run.pid, seen);
        let program = owncord_platform::install::program().ok();
        let program = program.as_deref().and_then(Path::file_name);
        let program = program.unwrap_or_default().to_string_lossy();
        self.judge(&program, &record)
    }

    fn judge(self, program: &str, record: &SystemRecord) -> LastRun {
        let Self { run, crash } = self;
        let ended = Ended {
            pid: run.pid,
            seen: run.seen_ms / 1_000,
            program,
        };
        // The crash itself is later than the last sign of life.
        let crashed_ms = (crash.as_deref())
            .and_then(|line| line.rsplit_once("at=")?.1.parse::<i64>().ok())
            .map_or(0, |at| at.saturating_mul(1_000));
        let seen_ms = run.seen_ms.max(crashed_ms);
        let (recorded, more) =
            read_record(ended, &record.core_dump, &record.kernel, &record.event_log);
        let ending = if run.panic.is_some() || crash.is_some() {
            Ending::Crashed
        } else {
            recorded.unwrap_or(if run.frozen {
                Ending::Froze
            } else {
                Ending::Unknown
            })
        };
        let panic = run.panic.map(|why| format!("panic: {why}"));
        let stack = run.stack.map(|calls| format!("stack: {calls}"));
        let crash = crash.map(|line| format!("native crash: {line}"));
        let found: Vec<String> = (panic.into_iter().chain(stack))
            .chain(crash)
            .chain(more)
            .collect();
        tracing::warn!(
            ?ending,
            version = %run.version,
            pid = run.pid,
            seen_ms,
            memory_mib = run.memory_mib,
            "the last run did not come to its end"
        );
        for line in &found {
            tracing::warn!("last run: {line}");
        }
        LastRun {
            version: run.version,
            started_ms: run.started_ms,
            seen_ms,
            memory_mib: run.memory_mib,
            ending,
            found,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn left(run: Run, crash: Option<&str>) -> LeftRun {
        let crash = crash.map(Into::into);
        LeftRun { run, crash }
    }

    // One test: a process has one crash handler.
    #[test]
    fn only_a_run_that_did_not_end_is_left() {
        let dir = crate::test_support::Scratch::new();
        let (watch, before) = RunWatch::start(dir.path(), "1.0.0");
        assert!(before.is_none(), "the first run ever");
        watch.sign_of_life(true);
        let file = dir.path().join(RUN_FILE);
        // As a crash leaves it: nothing is tidied up.
        let bytes = std::fs::read(&file).unwrap();
        watch.ended();
        assert!(!file.exists());
        watch.sign_of_life(false);
        watch.panicked("late", "");
        assert!(!file.exists(), "a run that ended stays ended");
        drop(watch);

        std::fs::write(&file, bytes).unwrap();
        std::fs::write(dir.path().join(CRASH_FILE), "code=SIGSEGV thread=7 at=9\n").unwrap();
        let (watch, before) = RunWatch::start(dir.path(), "1.0.1");
        let before = before.unwrap();
        assert_eq!((&*before.run.version, before.run.frozen), ("1.0.0", true));
        assert_eq!(before.crash.as_deref(), Some("code=SIGSEGV thread=7 at=9"));
        watch.panicked("index out of bounds", "app+0x1f lib.so+0x2");
        let run: Run = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(run.panic.as_deref(), Some("index out of bounds"));
        assert_eq!(run.stack.as_deref(), Some("app+0x1f lib.so+0x2"));
        assert_eq!(run.version, "1.0.1");
        drop(watch);

        // Half a file still tells that a run was left.
        std::fs::write(&file, "{\"vers").unwrap();
        let (_, before) = RunWatch::start(dir.path(), "1.0.2");
        assert!(before.is_some_and(|b| b.crash.is_none()));
    }

    #[test]
    fn the_ending_follows_the_evidence() {
        let none = SystemRecord::default();
        let run = Run {
            pid: 77,
            ..Run::default()
        };
        let judge = |run: &Run, crash, record: &SystemRecord| {
            left(run.clone(), crash).judge("owncord-native", record)
        };
        assert_eq!(judge(&run, None, &none).ending, Ending::Unknown);
        let frozen = Run {
            frozen: true,
            ..run.clone()
        };
        assert_eq!(judge(&frozen, None, &none).ending, Ending::Froze);
        let memory = SystemRecord {
            kernel: "Out of memory: Killed process 77 (owncord-native)".into(),
            ..none.clone()
        };
        assert_eq!(judge(&frozen, None, &memory).ending, Ending::OutOfMemory);
        let last = judge(&run, Some("code=SIGABRT thread=1 at=90"), &memory);
        assert_eq!((last.ending, last.seen_ms), (Ending::Crashed, 90_000));
        assert_eq!(last.found.len(), 2);
        let fell = Run {
            panic: Some("no".into()),
            stack: Some("app+0x1f lib.so+0x2".into()),
            ..run
        };
        let last = judge(&fell, None, &none);
        assert_eq!(last.ending, Ending::Crashed);
        assert_eq!(last.found, ["panic: no", "stack: app+0x1f lib.so+0x2"]);
    }
}
