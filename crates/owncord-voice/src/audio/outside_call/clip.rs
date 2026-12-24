//! Playout for audio clips in messages (D-156): one 48 kHz stream on the
//! default output device, on its own thread and apart from the call, so a
//! clip plays with or without one. The caller's fill runs in the device
//! callback, under the same rules as the call's (no wait, no allocation).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use owncord_voice_api::DeviceId;

use super::super::backend::{Backend, Direction, OpenStream, OutputCallback, StreamHealth};
use super::super::frames::FOLLOW_EVERY;
use super::super::host::with_shared_host;
use super::super::reopen::{HEALTH_EVERY, Reopen};

/// A clip's fill: interleaved f32 `out` and its channel count.
pub type ClipFill = Box<dyn FnMut(&mut [f32], usize) + Send + 'static>;

/// A clip's output stream; dropping it stops the sound and closes the
/// device on the clip thread.
#[derive(Debug)]
pub struct ClipOutput {
    failed: Arc<AtomicBool>,
    _stop: SyncSender<()>,
}

impl ClipOutput {
    /// Opens the default output and runs `fill` (interleaved f32 and the
    /// channel count, at [`SAMPLE_RATE`](super::super::SAMPLE_RATE)) until this is
    /// dropped, on another output when that one goes away or is the default
    /// no longer. Returns at once: a clip that no output takes shows up as
    /// [`failed`](Self::failed).
    pub fn start(fill: ClipFill) -> Self {
        let failed = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = sync_channel::<()>(1);
        let flag = Arc::clone(&failed);
        let spawned = std::thread::Builder::new()
            .name("oc-clip".into())
            .spawn(move || {
                with_shared_host(|host| play_on(host, fill, &flag, &stopped, FOLLOW_EVERY));
            });
        if spawned.is_err() {
            failed.store(true, Ordering::Release);
        }
        Self {
            failed,
            _stop: stop,
        }
    }

    /// No output takes it (any more).
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

/// An open output of the clip.
struct Playing {
    on: DeviceId,
    health: Arc<StreamHealth>,
    _stream: OpenStream,
}

/// Plays `fill` on the default output until the other end of `stopped` is
/// gone. A stream that stops is opened again, and a default that moved is
/// followed every `follow`; the clip goes on where it was. `flag` is set
/// once no output takes it.
fn play_on(
    host: &mut dyn Backend,
    fill: ClipFill,
    flag: &AtomicBool,
    stopped: &Receiver<()>,
    follow: Duration,
) {
    // Only another output's callback takes it, for the moment both are open.
    let fill = Arc::new(Mutex::new(fill));
    let mut reopen = Reopen::new();
    let mut playing: Option<Playing> = None;
    let mut listed = Instant::now();
    loop {
        if playing.is_none() {
            playing = default_output(host).and_then(|d| open(host, d, &fill));
            if playing.is_some() {
                reopen.opened();
            } else if !reopen.go_on() {
                break;
            }
        }
        if stopped.recv_timeout(HEALTH_EVERY) != Err(RecvTimeoutError::Timeout) {
            return;
        }
        let Some(now) = &playing else {
            continue;
        };
        if now.health.failed() {
            playing = None;
            if !reopen.after_a_stop() {
                break;
            }
        } else if listed.elapsed() >= follow {
            listed = Instant::now();
            // The old output plays until the new one is open.
            if let Some(next) = default_output(host)
                .filter(|d| *d != now.on)
                .and_then(|d| open(host, d, &fill))
            {
                playing = Some(next);
                reopen.opened();
            }
        }
    }
    flag.store(true, Ordering::Release);
}

fn default_output(host: &mut dyn Backend) -> Option<DeviceId> {
    let devices = host.list(Direction::Output).ok()?;
    devices.into_iter().next().map(|d| d.id)
}

fn open(host: &mut dyn Backend, on: DeviceId, fill: &Arc<Mutex<ClipFill>>) -> Option<Playing> {
    let health = Arc::new(StreamHealth::default());
    let fill = Arc::clone(fill);
    let play: OutputCallback = Box::new(move |out, channels| match fill.try_lock() {
        Ok(mut fill) => fill(out, channels),
        Err(_) => out.fill(0.),
    });
    match host.open_output(&on, play, Arc::clone(&health)) {
        Ok(stream) => Some(Playing {
            on,
            health,
            _stream: stream,
        }),
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "clip output did not open");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::{DeviceInfo, DeviceKind};

    use super::super::super::backend::{BackendError, Fault, InputFactory};
    use super::super::super::reopen::SETTLED;
    use super::*;

    /// Outputs that play when the test says so.
    #[derive(Default)]
    struct Rig {
        outputs: Vec<&'static str>,
        /// Streams break as soon as they are open.
        broken: bool,
        opened: Vec<String>,
        open: Vec<(OutputCallback, Arc<StreamHealth>, Arc<()>)>,
    }

    #[derive(Clone, Default)]
    struct Host(Arc<Mutex<Rig>>);

    impl Backend for Host {
        fn list(&mut self, _: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
            let rig = self.0.lock().unwrap();
            Ok((rig.outputs.iter().enumerate())
                .map(|(n, id)| DeviceInfo {
                    id: DeviceId(Arc::from(*id)),
                    kind: DeviceKind::AudioOutput,
                    name: Arc::from(*id),
                    is_default: n == 0,
                })
                .collect())
        }

        fn open_input(
            &mut self,
            _: &DeviceId,
            _: InputFactory<'_>,
            _: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            Err(BackendError("no input here".into()))
        }

        fn open_output(
            &mut self,
            id: &DeviceId,
            data: OutputCallback,
            health: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            let mut rig = self.0.lock().unwrap();
            if rig.broken {
                health.report(Fault::Fatal);
            }
            let stream = Arc::new(());
            rig.opened.push(id.0.to_string());
            rig.open.push((data, health, Arc::clone(&stream)));
            Ok(Box::new(stream))
        }
    }

    impl Host {
        fn set(&self, outputs: &[&'static str]) {
            self.0.lock().unwrap().outputs = outputs.to_vec();
        }

        /// The next three samples of the only output that is open now.
        fn hear(&self) -> [f32; 3] {
            let mut out = [9.; 3];
            wait_until("one output", || {
                let mut rig = self.0.lock().unwrap();
                rig.open
                    .retain(|(.., stream)| Arc::strong_count(stream) > 1);
                rig.open.len() == 1
            });
            self.0.lock().unwrap().open[0].0(&mut out, 1);
            out
        }

        fn wait_opened(&self, outputs: &[&str]) {
            wait_until("the outputs", || self.0.lock().unwrap().opened == outputs);
        }
    }

    fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !cond() {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }

    /// A clip that counts its samples, played on `host` while `with` runs;
    /// whether it failed.
    fn play(host: &Host, with: impl FnOnce(&AtomicBool)) -> bool {
        let mut at = 0.;
        let count: ClipFill = Box::new(move |out, _| {
            for o in out {
                *o = at;
                at += 1.;
            }
        });
        let failed = AtomicBool::new(false);
        let (stop, stopped) = sync_channel::<()>(1);
        let follow = Duration::from_millis(20);
        std::thread::scope(|s| {
            let (mut host, flag) = (host.clone(), &failed);
            s.spawn(move || play_on(&mut host, count, flag, &stopped, follow));
            with(&failed);
            drop(stop);
        });
        failed.into_inner()
    }

    #[test]
    fn a_clip_goes_on_where_it_was_when_its_output_goes_away() {
        let host = Host::default();
        host.set(&["headset", "speakers"]);
        let failed = play(&host, |_| {
            assert_eq!(host.hear(), [0., 1., 2.]);
            std::thread::park_timeout(SETTLED);
            // Edge case: the system names no other output yet.
            host.set(&[]);
            host.0.lock().unwrap().open[0].1.report(Fault::Fatal);
            wait_until("it closed", || {
                let rig = host.0.lock().unwrap();
                rig.open.iter().all(|(.., s)| Arc::strong_count(s) == 1)
            });
            host.set(&["speakers"]);
            host.wait_opened(&["headset", "speakers"]);
            assert_eq!(host.hear(), [3., 4., 5.]);
        });
        assert!(!failed);
    }

    #[test]
    fn a_clip_follows_the_default_output() {
        let host = Host::default();
        host.set(&["speakers"]);
        let failed = play(&host, |_| {
            assert_eq!(host.hear(), [0., 1., 2.]);
            host.set(&["headset", "speakers"]);
            host.wait_opened(&["speakers", "headset"]);
            assert_eq!(host.hear(), [3., 4., 5.]);
        });
        assert!(!failed);
    }

    #[test]
    fn a_clip_fails_once_no_output_takes_it() {
        let host = Host::default();
        let fails = |f: &AtomicBool| wait_until("the end", || f.load(Ordering::Acquire));
        assert!(play(&host, fails), "no output at all");
        host.set(&["speakers"]);
        host.0.lock().unwrap().broken = true;
        assert!(play(&host, fails));
        host.wait_opened(&["speakers"]);
        host.0.lock().unwrap().broken = false;
        let failed = play(&host, |failed| {
            host.hear();
            std::thread::park_timeout(SETTLED);
            host.set(&[]);
            host.0.lock().unwrap().open[0].1.report(Fault::Fatal);
            fails(failed);
        });
        assert!(failed, "it ran, and nothing is there to go on with");
    }
}
