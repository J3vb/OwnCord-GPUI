//! Whether the window still answers, and how much memory the app uses
//! (DIAG): a beat on the UI thread every two seconds, and a thread that notes
//! when it stops. Freezes, a computer that slept and the memory go into the
//! log and the event log as numbers, and the servers hear of the sleep. The
//! thread also keeps the file with other libraries' error output small.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui::{App, Context, Global, Task, Window};
use owncord_client::ClientHandle;
use owncord_client::event_log::{Event, EventLog};
use owncord_client::last_run::{RunWatch, SIGN_EVERY};
use owncord_client::platform::{ErrorFile, memory_mib};

/// How often the UI thread says that it runs. Each wakes an idle app, also
/// one in the tray: no more often than [`FROZEN`] needs.
const BEAT: Duration = Duration::from_secs(2);
/// How often the watching thread looks.
const LOOK: Duration = Duration::from_secs(2);
/// Without a beat for this long, the window hangs, as long as Windows waits
/// before it says "Not responding". More than a beat and a look apart.
const FROZEN: Duration = Duration::from_secs(5);
/// When this much time of day passed between two looks, the computer slept.
/// Not the steady clock: on Linux it stands still meanwhile. A clock that is
/// set by hand reads as sleep too.
const SLEPT: Duration = Duration::from_secs(10);
/// How often the memory is noted.
const MEMORY_EVERY: Duration = Duration::from_secs(10 * 60);
/// How often the size of the error file is checked.
const ERRORS_EVERY: Duration = Duration::from_secs(10);

/// What a look found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finding {
    /// The computer slept for about this long.
    Slept(Duration),
    /// The window stopped answering.
    Froze,
    /// It answers again, after this long.
    Answers(Duration),
}

/// Judges the beats. Times are since one start.
#[derive(Debug, Default)]
struct Pulse {
    /// The time of day at the last look.
    looked: Option<Duration>,
    /// The beat a freeze started after.
    frozen_since: Option<Duration>,
    /// Beats missed before this are the sleep's.
    from: Duration,
}

impl Pulse {
    fn look(&mut self, now: Duration, beat: Duration, clock: Duration) -> Option<Finding> {
        let gap = clock.saturating_sub(self.looked.unwrap_or(clock));
        self.looked = Some(clock);
        if beat.is_zero() {
            // Still starting: nothing answered yet.
            self.from = now;
            return None;
        }
        if gap >= SLEPT {
            self.from = now;
            self.frozen_since = None;
            return Some(Finding::Slept(gap));
        }
        if let Some(since) = self.frozen_since {
            if beat > since {
                self.frozen_since = None;
                return Some(Finding::Answers(beat.saturating_sub(since)));
            }
            return None;
        }
        if now.saturating_sub(beat.max(self.from)) >= FROZEN {
            self.frozen_since = Some(beat);
            return Some(Finding::Froze);
        }
        None
    }
}

fn time_of_day() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The event log, for the windows opened later.
struct Events(Arc<EventLog>);

impl Global for Events {}

/// Calls `look` every [`LOOK`] and at each nudge, until every sender of
/// `nudged` is gone.
fn watch(nudged: &Receiver<()>, mut look: impl FnMut()) {
    while nudged.recv_timeout(LOOK) != Err(RecvTimeoutError::Disconnected) {
        look();
    }
}

/// Starts the beat and its watcher; both end when the returned task is
/// dropped.
pub fn start(
    client: ClientHandle,
    events: Arc<EventLog>,
    errors: Option<ErrorFile>,
    run: Option<RunWatch>,
    cx: &mut App,
) -> Task<()> {
    cx.set_global(Events(Arc::clone(&events)));
    let start = Instant::now();
    let beat = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&beat);
    // Held by the UI task: the thread ends with it.
    let (nudge, nudged) = sync_channel::<()>(1);
    // Where the system says that it woke up, the watcher looks at once. It
    // alone judges what a sleep was, so the servers hear of each one once.
    let wakes = cx.on_system_wake(move |_| {
        let _ = nudge.try_send(());
    });
    let watcher = std::thread::Builder::new()
        .name("oc-health".into())
        .spawn(move || {
            let mut pulse = Pulse::default();
            let mut memory_at = Duration::ZERO;
            let mut errors_at = Duration::ZERO;
            let mut sign_at = SIGN_EVERY;
            watch(&nudged, || {
                let now = start.elapsed();
                let beat = Duration::from_millis(seen.load(Ordering::Relaxed));
                if let Some(found) = pulse.look(now, beat, time_of_day()) {
                    note(found, &events);
                    if let Finding::Slept(asleep) = found {
                        client.woke(asleep);
                    }
                    // A freeze may be the last thing that is seen of this run.
                    sign_at = now;
                }
                if let Some(run) = run.as_ref().filter(|_| now >= sign_at) {
                    sign_at = now + SIGN_EVERY;
                    run.sign_of_life(pulse.frozen_since.is_some());
                }
                if let Some(errors) = errors.as_ref().filter(|_| now >= errors_at) {
                    errors_at = now + ERRORS_EVERY;
                    // Tried again next time; a warning each time helps nobody.
                    let _ = errors.check_size();
                }
                if now >= memory_at {
                    memory_at = now + MEMORY_EVERY;
                    if let Some(mib) = memory_mib() {
                        tracing::info!(mib, "memory in use");
                        events.record(Event::Memory { mib });
                    }
                }
            });
        });
    if let Err(e) = watcher {
        tracing::warn!(error = %e, "freezes are not noticed in this run");
    }
    cx.spawn(async move |cx| {
        let _wakes = wakes;
        loop {
            beat.store(millis(start.elapsed()).max(1), Ordering::Relaxed);
            cx.background_executor().timer(BEAT).await;
        }
    })
}

fn note(found: Finding, events: &EventLog) {
    match found {
        Finding::Slept(gap) => {
            let asleep_ms = millis(gap);
            tracing::info!(asleep_ms, "the computer slept");
            events.record(Event::Resumed { asleep_ms });
        }
        Finding::Froze => tracing::warn!("the window does not answer"),
        Finding::Answers(gap) => {
            let ms = millis(gap);
            tracing::warn!(ms, "the window answers again");
            events.record(Event::Froze { ms });
        }
    }
}

/// Records when the window of `cx` becomes the active one or stops being it.
pub fn follow_window<T: 'static>(window: &mut Window, cx: &mut Context<T>) {
    cx.observe_window_activation(window, |_, window, cx| {
        if let Some(Events(events)) = cx.try_global::<Events>() {
            events.record(Event::Window {
                active: window.is_window_active(),
            });
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_freeze_is_noted_once_and_when_it_ends() {
        let mut p = Pulse::default();
        let mut look = |now, beat| p.look(ms(now), ms(beat), ms(now));
        for now in [500, 4_000, 8_000] {
            assert_eq!(look(now, 0), None, "a slow start is no freeze");
        }
        let mut p = Pulse::default();
        let mut look = |now, beat| p.look(ms(now), ms(beat), ms(now));
        assert_eq!(look(1_500, 1_000), None);
        for now in [3_000, 5_000, 5_900] {
            assert_eq!(look(now, 1_000), None);
        }
        assert_eq!(look(6_100, 1_000), Some(Finding::Froze));
        assert_eq!(look(9_000, 1_000), None);
        assert_eq!(look(9_500, 9_200), Some(Finding::Answers(ms(8_200))));
        assert_eq!(look(10_000, 9_200), None);
    }

    #[test]
    fn a_nudge_makes_the_watcher_look_at_once() {
        let (nudge, nudged) = sync_channel(1);
        let (looked, looks) = sync_channel(4);
        let started = Instant::now();
        let watcher = std::thread::spawn(move || {
            watch(&nudged, || looked.send(started.elapsed()).unwrap());
        });
        nudge.send(()).unwrap();
        assert!(looks.recv().unwrap() < LOOK);
        drop(nudge);
        watcher.join().unwrap();
    }

    // Edge case: a computer that slept is no freeze, whether the steady
    // clock ran on meanwhile (Windows) or stood still (Linux).
    #[test]
    fn a_computer_that_slept_did_not_freeze() {
        for ran_on in [0, 60_000] {
            let mut p = Pulse::default();
            let mut look = |now, beat| {
                let clock = if now > 500 && ran_on == 0 {
                    now + 60_000
                } else {
                    now
                };
                p.look(ms(now), ms(beat), ms(clock))
            };
            assert_eq!(look(500, 1), None);
            let woke = 1_000 + ran_on;
            assert_eq!(look(woke, 1), Some(Finding::Slept(ms(60_500))));
            assert_eq!(look(woke + 500, 1), None, "the beat gets its time");
            assert_eq!(look(woke + 1_000, woke + 700), None);
            // It does hang after it woke up.
            assert_eq!(look(woke + 5_800, woke + 700), Some(Finding::Froze));
        }
    }
}
