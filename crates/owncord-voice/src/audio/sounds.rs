//! Playout for the app's own sounds (D-231): short mono samples, each on a
//! stream of its own that the OS mixes with the call and with each other,
//! in or out of a call. One thread owns the host and the streams; it starts
//! with the first sound and sleeps without waking while nothing plays.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/native_voice/app_sound.rs`: at most [`MAX_SOUNDS`]
//! at once (the oldest is cut), and a stream is kept [`DRAIN`] past its end.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use owncord_voice_api::DeviceId;

use super::SAMPLE_RATE;
use super::backend::{Backend, BackendError, Direction, OpenStream, OutputCallback, StreamHealth};
use super::host::CpalHost;

/// The most sounds playing at once.
pub const MAX_SOUNDS: usize = 8;
/// The most commands waiting for the sound thread.
const MAX_WAITING: usize = 16;
/// How long past its end a sound's stream is kept, so the device drains it.
const DRAIN: Duration = Duration::from_millis(300);
/// A sound that waited longer than this for a slow device is dropped: it
/// would be about something long past.
const MAX_LATE: Duration = Duration::from_secs(1);
/// How long the host is kept once nothing plays. A new one finds the sound
/// server again after that was restarted.
const HOST_KEPT: Duration = Duration::from_secs(30);

/// Makes a sound's mono samples at [`SAMPLE_RATE`], on the sound thread.
pub type SoundSamples = Box<dyn FnOnce() -> Arc<[f32]> + Send>;

/// Makes the host, on the sound thread; again after the host failed.
type HostFactory = Box<dyn FnMut() -> Box<dyn Backend> + Send>;

enum Command {
    Play {
        id: u64,
        samples: SoundSamples,
        device: Option<DeviceId>,
        asked: Instant,
    },
    Stop(u64),
}

/// The app's sound player.
pub struct SoundOutput {
    next: AtomicU64,
    thread: Mutex<Lazy>,
}

enum Lazy {
    /// No sound played yet.
    Idle(HostFactory),
    Running(SyncSender<Command>),
    /// The thread did not start, or ended.
    Failed,
}

impl std::fmt::Debug for SoundOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SoundOutput").finish_non_exhaustive()
    }
}

impl Default for SoundOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundOutput {
    /// A player on the system's devices. Starts nothing yet.
    pub fn new() -> Self {
        Self::with_host(Box::new(|| Box::new(CpalHost::new())))
    }

    pub(super) fn with_host(host: HostFactory) -> Self {
        Self {
            next: AtomicU64::new(1),
            thread: Mutex::new(Lazy::Idle(host)),
        }
    }

    /// Plays `samples` once on output `device`, or on the default when it
    /// is `None` or not there. Returns at once with the sound's id. A sound
    /// no device takes is dropped and logged.
    pub fn play(&self, samples: SoundSamples, device: Option<DeviceId>) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.send(
            Command::Play {
                id,
                samples,
                device,
                asked: Instant::now(),
            },
            true,
        );
        id
    }

    /// Cuts sound `id`; one that ended is left alone.
    pub fn stop(&self, id: u64) {
        self.send(Command::Stop(id), false);
    }

    fn send(&self, command: Command, start: bool) {
        let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        if start && matches!(*thread, Lazy::Idle(_)) {
            let Lazy::Idle(host) = std::mem::replace(&mut *thread, Lazy::Failed) else {
                return;
            };
            let (tx, rx) = sync_channel(MAX_WAITING);
            let spawned = std::thread::Builder::new()
                .name("oc-sounds".into())
                .spawn(move || Player::new(host, HOST_KEPT).run(&rx));
            match spawned {
                Ok(_) => *thread = Lazy::Running(tx),
                Err(e) => {
                    tracing::warn!(target: "owncord_voice", error = %e, "app sounds are off");
                }
            }
        }
        if let Lazy::Running(tx) = &*thread {
            // Full: a device takes its time to open. What nobody would hear
            // on time is dropped, as every sound is short.
            match tx.try_send(command) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    tracing::debug!(target: "owncord_voice", "the sound thread is busy");
                }
                Err(TrySendError::Disconnected(_)) => {
                    tracing::warn!(target: "owncord_voice", "the sound thread ended; app sounds are off");
                    *thread = Lazy::Failed;
                }
            }
        }
    }
}

struct Playing {
    id: u64,
    until: Instant,
    _stream: OpenStream,
}

struct Player {
    make: HostFactory,
    host: Option<Box<dyn Backend>>,
    /// How long the host outlives the last sound.
    kept: Duration,
    playing: VecDeque<Playing>,
}

impl Player {
    fn new(make: HostFactory, kept: Duration) -> Self {
        Self {
            make,
            host: None,
            kept,
            playing: VecDeque::new(),
        }
    }

    fn run(mut self, commands: &Receiver<Command>) {
        loop {
            let next = self.playing.iter().map(|p| p.until).min();
            let command = match next {
                Some(at) => commands.recv_timeout(at.saturating_duration_since(Instant::now())),
                None if self.host.is_some() => {
                    let command = commands.recv_timeout(self.kept);
                    if matches!(command, Err(RecvTimeoutError::Timeout)) {
                        self.host = None;
                    }
                    command
                }
                None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match command {
                Ok(Command::Play {
                    id,
                    samples,
                    device,
                    asked,
                }) => {
                    if asked.elapsed() < MAX_LATE {
                        self.play(id, &samples(), device.as_ref());
                    }
                }
                Ok(Command::Stop(id)) => self.playing.retain(|p| p.id != id),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            self.playing.retain(|p| p.until > now);
        }
    }

    fn play(&mut self, id: u64, samples: &Arc<[f32]>, device: Option<&DeviceId>) {
        // A host whose sound server went away fails until it is made anew.
        let stream = self.open(samples, device).or_else(|_| {
            self.host = None;
            self.open(samples, device)
        });
        match stream {
            Ok(stream) => {
                while self.playing.len() >= MAX_SOUNDS {
                    self.playing.pop_front();
                }
                let length = Duration::from_secs_f64(samples.len() as f64 / f64::from(SAMPLE_RATE));
                self.playing.push_back(Playing {
                    id,
                    until: Instant::now() + length + DRAIN,
                    _stream: stream,
                });
            }
            Err(e) => {
                tracing::warn!(target: "owncord_voice", error = %e, "an app sound did not play");
            }
        }
    }

    /// Opens a stream for `samples` on `device`; on the default when that
    /// one is not there or does not open.
    fn open(
        &mut self,
        samples: &Arc<[f32]>,
        device: Option<&DeviceId>,
    ) -> Result<OpenStream, BackendError> {
        let host = self.host.get_or_insert_with(|| (self.make)());
        let listed = host.list(Direction::Output)?;
        let chosen = device.and_then(|id| listed.iter().find(|d| d.id == *id));
        let fallback = listed
            .first()
            .filter(|d| chosen.is_none_or(|c| c.id != d.id));
        let mut last = BackendError("no output device".into());
        for d in chosen.into_iter().chain(fallback) {
            let health = Arc::new(StreamHealth::default());
            match host.open_output(&d.id, once(Arc::clone(samples)), health) {
                Ok(stream) => return Ok(stream),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

/// The device callback for one sound: the samples on the first two
/// channels, then silence.
fn once(samples: Arc<[f32]>) -> OutputCallback {
    let mut at = 0;
    Box::new(move |out, channels| {
        for frame in out.chunks_mut(channels.max(1)) {
            let s = samples.get(at).copied().unwrap_or(0.);
            at = (at + 1).min(samples.len());
            for (c, o) in frame.iter_mut().enumerate() {
                *o = if c < 2 { s } else { 0. };
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::{DeviceInfo, DeviceKind};

    use super::super::backend::InputFactory;
    use super::*;

    /// A scripted output side.
    #[derive(Default)]
    struct Rig {
        outputs: Vec<&'static str>,
        /// Opens that fail before one works.
        broken: usize,
        hosts: usize,
        hosts_gone: usize,
        /// Devices opened, in order.
        opened: Vec<String>,
        /// The open streams' callbacks, by serial.
        streams: Vec<(usize, OutputCallback)>,
    }

    type SharedRig = Arc<Mutex<Rig>>;

    struct FakeHost(SharedRig);

    impl Drop for FakeHost {
        fn drop(&mut self) {
            self.0.lock().unwrap().hosts_gone += 1;
        }
    }

    struct Closes(SharedRig, usize);

    impl Drop for Closes {
        fn drop(&mut self) {
            self.0.lock().unwrap().streams.retain(|(n, _)| *n != self.1);
        }
    }

    impl Backend for FakeHost {
        fn list(&mut self, _: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
            let rig = self.0.lock().unwrap();
            Ok(rig
                .outputs
                .iter()
                .enumerate()
                .map(|(i, name)| DeviceInfo {
                    id: DeviceId(Arc::from(*name)),
                    name: Arc::from(*name),
                    kind: DeviceKind::AudioOutput,
                    is_default: i == 0,
                    infrared: false,
                })
                .collect())
        }

        fn open_input(
            &mut self,
            _: &DeviceId,
            _: InputFactory<'_>,
            _: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            Err(BackendError("no input".into()))
        }

        fn open_output(
            &mut self,
            id: &DeviceId,
            data: OutputCallback,
            _: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            let mut rig = self.0.lock().unwrap();
            if rig.broken > 0 {
                rig.broken -= 1;
                return Err(BackendError("gone".into()));
            }
            rig.opened.push(id.0.to_string());
            let serial = rig.opened.len();
            rig.streams.push((serial, data));
            Ok(Box::new(Closes(Arc::clone(&self.0), serial)))
        }
    }

    fn start(outputs: &[&'static str]) -> (SharedRig, SoundOutput) {
        let rig = SharedRig::default();
        rig.lock().unwrap().outputs = outputs.to_vec();
        let host = Arc::clone(&rig);
        let out = SoundOutput::with_host(Box::new(move || {
            host.lock().unwrap().hosts += 1;
            Box::new(FakeHost(Arc::clone(&host)))
        }));
        (rig, out)
    }

    fn device(id: &str) -> Option<DeviceId> {
        Some(DeviceId(Arc::from(id)))
    }

    /// Waits (real time, the sound thread runs on its own) for `cond`.
    fn wait_until(rig: &SharedRig, what: &str, cond: impl Fn(&Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !cond(&rig.lock().unwrap()) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }

    fn of(samples: Vec<f32>) -> SoundSamples {
        Box::new(move || samples.into())
    }

    fn second() -> SoundSamples {
        of(vec![0.5; SAMPLE_RATE as usize])
    }

    #[test]
    fn a_sound_plays_once_on_its_device_and_its_stream_closes() {
        let (rig, out) = start(&["speakers", "headset"]);
        assert_eq!(rig.lock().unwrap().hosts, 0, "nothing starts by itself");
        out.play(of(vec![0.5, 0.25]), device("headset"));
        wait_until(&rig, "a stream", |r| !r.streams.is_empty());
        let mut buf = [9.; 9];
        rig.lock().unwrap().streams[0].1(&mut buf, 3);
        assert_eq!(buf, [0.5, 0.5, 0., 0.25, 0.25, 0., 0., 0., 0.]);
        wait_until(&rig, "the end", |r| r.streams.is_empty());
        out.play(of(vec![0.5]), None);
        out.play(of(vec![0.5]), device("unplugged"));
        wait_until(&rig, "both", |r| r.opened.len() == 3);
        let rig = rig.lock().unwrap();
        assert_eq!(rig.opened, ["headset", "speakers", "speakers"]);
        assert_eq!(rig.hosts, 1);
    }

    /// Edge case: many sounds at once, and one cut short.
    #[test]
    fn the_oldest_gives_way_and_a_stopped_sound_ends_at_once() {
        let (rig, out) = start(&["speakers"]);
        let ids: Vec<u64> = (0..=MAX_SOUNDS).map(|_| out.play(second(), None)).collect();
        wait_until(&rig, "all opened", |r| r.opened.len() == MAX_SOUNDS + 1);
        wait_until(&rig, "the first cut", |r| r.streams.len() == MAX_SOUNDS);
        assert_eq!(rig.lock().unwrap().streams[0].0, 2);
        out.stop(ids[1]);
        out.stop(ids[0]);
        wait_until(&rig, "the second cut", |r| r.streams.len() < MAX_SOUNDS);
        assert_eq!(rig.lock().unwrap().streams[0].0, 3);
    }

    /// Edge case: the sound server went away since the last sound.
    #[test]
    fn a_failed_host_is_made_anew_once() {
        let (rig, out) = start(&["speakers"]);
        rig.lock().unwrap().broken = 1;
        out.play(second(), None);
        wait_until(&rig, "a stream", |r| r.streams.len() == 1);
        assert_eq!(rig.lock().unwrap().hosts, 2);
        // Nothing opens: the sound is dropped, the next one plays.
        rig.lock().unwrap().broken = 2;
        out.play(second(), None);
        out.play(second(), None);
        wait_until(&rig, "the next one", |r| r.streams.len() == 2);
    }

    /// Edge case: a device that took its time leaves old sounds behind, and
    /// a host nobody used for a while is made anew.
    #[test]
    fn an_old_sound_is_dropped_and_an_idle_host_let_go() {
        let rig = SharedRig::default();
        rig.lock().unwrap().outputs = vec!["speakers"];
        let host = Arc::clone(&rig);
        let make: HostFactory = Box::new(move || {
            host.lock().unwrap().hosts += 1;
            Box::new(FakeHost(Arc::clone(&host)))
        });
        let (tx, rx) = sync_channel(MAX_WAITING);
        let thread =
            std::thread::spawn(move || Player::new(make, Duration::from_millis(1)).run(&rx));
        let play = |device: &str, asked| {
            tx.send(Command::Play {
                id: 1,
                samples: of(vec![0.5]),
                device: self::device(device),
                asked,
            })
            .unwrap();
        };
        let long_ago = Instant::now().checked_sub(MAX_LATE * 2).unwrap();
        play("old", long_ago);
        play("speakers", Instant::now());
        wait_until(&rig, "the host to go", |r| r.hosts_gone == 1);
        assert_eq!(rig.lock().unwrap().opened, ["speakers"]);
        play("speakers", Instant::now());
        wait_until(&rig, "a new host", |r| r.opened.len() == 2);
        assert_eq!(rig.lock().unwrap().hosts, 2);
        drop(tx);
        thread.join().unwrap();
    }
}
