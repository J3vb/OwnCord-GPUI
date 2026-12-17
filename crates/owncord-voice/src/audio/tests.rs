//! The audio path against a scripted device host (no audio device in CI).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use owncord_proto::UserId;
use owncord_voice_api::{DeviceId, DeviceInfo, DeviceKind, DeviceSelection, PeerVolume};

use super::backend::{Backend, BackendError, Direction, InputCallback, OpenStream, OutputCallback};
use super::capture::{CaptureStage, FrameSink};
use super::frames::{FRAME, Framer, MAX_QUEUED, PEER_RING, PRIME, TRIM_AFTER};
use super::mixer::{MAX_LANES, mixer};
use super::{AudioEvent, AudioIo, SystemAudio};

// ── Framer ──────────────────────────────────────────────────────────────────

#[test]
fn the_framer_makes_exact_10ms_frames_from_odd_sized_callbacks() {
    let mut framer = Framer::default();
    let mut frames: Vec<Vec<i16>> = Vec::new();
    let mut next = 0_i16;
    for size in [1, 7, 333, 479, 480, 481, 1000, 2, 997] {
        let chunk: Vec<i16> = (0..size)
            .map(|_| {
                next = next.wrapping_add(1);
                next
            })
            .collect();
        framer.push(chunk, |f| frames.push(f.to_vec()));
    }
    let total: usize = [1, 7, 333, 479, 480, 481, 1000, 2, 997].iter().sum();
    assert_eq!(frames.len(), total / FRAME);
    assert_eq!(framer.pending(), total % FRAME);
    // Every frame is whole and the samples stay in order across callbacks.
    let mut expect = 0_i16;
    for f in &frames {
        assert_eq!(f.len(), FRAME);
        for s in f {
            expect = expect.wrapping_add(1);
            assert_eq!(*s, expect);
        }
    }
}

// ── Mixer and rings ─────────────────────────────────────────────────────────

fn uid(id: i64) -> UserId {
    UserId::new(id).unwrap()
}

/// One 10 ms mono pull.
fn pull(m: &super::mixer::SharedMixer) -> Vec<f32> {
    let mut out = vec![0.0; FRAME];
    m.render(&mut out, 1);
    out
}

fn level(v: i16) -> f32 {
    f32::from(v) / 32768.0
}

#[test]
fn a_ring_plays_only_once_primed_and_primes_again_after_running_dry() {
    let (m, mut ctl) = mixer();
    let mut feed = ctl.add(Some(uid(1)));
    feed.push(&vec![1000; PRIME - 1]);
    assert!(pull(&m).iter().all(|s| *s == 0.0), "not primed yet");
    feed.push(&[1000]);
    let out = pull(&m);
    assert!(out.iter().all(|s| (*s - level(1000)).abs() < 1e-6));
    // 20 ms left: two more pulls, then one that finds it dry.
    pull(&m);
    pull(&m);
    assert!(pull(&m).iter().all(|s| *s == 0.0));
    feed.push(&vec![1000; FRAME]);
    assert!(
        pull(&m).iter().all(|s| *s == 0.0),
        "ran dry: waits for the prime again"
    );
}

#[test]
fn a_ring_over_its_cap_drops_its_oldest_audio_back_to_the_prime() {
    let (m, mut ctl) = mixer();
    let mut feed = ctl.add(None);
    // 230 ms: older audio is 1, the newest 30 ms is 2.
    let old = MAX_QUEUED + FRAME * 3 - PRIME;
    feed.push(&vec![1; old]);
    feed.push(&vec![2; PRIME]);
    let out = pull(&m);
    assert!(
        out.iter().all(|s| (*s - level(2)).abs() < 1e-9),
        "only the newest audio plays"
    );
    m.with(|mx| assert_eq!(mx.lanes(), 1));
}

#[test]
fn a_full_ring_drops_the_newest_audio_when_nothing_plays() {
    let (_m, mut ctl) = mixer();
    let mut feed = ctl.add(None);
    assert_eq!(feed.push(&vec![1; PEER_RING]), 0);
    assert_eq!(feed.push(&[1; 10]), 10);
}

#[test]
fn a_backlog_that_stays_two_seconds_is_trimmed_to_the_prime() {
    let (m, mut ctl) = mixer();
    let mut feed = ctl.add(None);
    // A steady backlog: 100 ms queued, refilled by each pull's size.
    feed.push(&vec![5; FRAME * 10]);
    let mut pulls = 0;
    let trimmed = loop {
        pull(&m);
        pulls += 1;
        feed.push(&vec![5; FRAME]);
        if pulls * FRAME >= TRIM_AFTER {
            break pulls;
        }
    };
    // After the trim the ring holds the prime plus what was pushed since.
    let mut out = vec![0.0; FRAME * 10];
    m.render(&mut out, 1);
    let played = out.iter().filter(|s| **s != 0.0).count();
    assert!(
        played <= PRIME + FRAME,
        "backlog trimmed after {trimmed} pulls: {played} samples queued"
    );
    // Before two seconds nothing is trimmed: a short burst keeps its audio.
    let (m2, mut ctl2) = mixer();
    let mut feed2 = ctl2.add(None);
    feed2.push(&vec![5; FRAME * 10]);
    for _ in 0..10 {
        pull(&m2);
        feed2.push(&vec![5; FRAME]);
    }
    let mut out = vec![0.0; FRAME * 10];
    m2.render(&mut out, 1);
    assert_eq!(out.iter().filter(|s| **s != 0.0).count(), FRAME * 10);
}

#[test]
fn volume_peer_mute_and_deafen_shape_the_mix() {
    let (m, mut ctl) = mixer();
    ctl.set_gain(uid(1), 0.5);
    let mut a = ctl.add(Some(uid(1)));
    let mut b = ctl.add(Some(uid(2)));
    a.push(&vec![10_000; PRIME]);
    b.push(&vec![2_000; PRIME]);
    let out = pull(&m);
    let want = level(10_000) * 0.5 + level(2_000);
    assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);

    // A peer at 0 % is muted locally; its ring keeps draining.
    ctl.set_gain(uid(2), 0.0);
    let out = pull(&m);
    assert!(out.iter().all(|s| (*s - level(10_000) * 0.5).abs() < 1e-6));

    // 200 % doubles.
    ctl.set_gain(uid(1), 2.0);
    let out = pull(&m);
    assert!(out.iter().all(|s| (*s - level(10_000) * 2.0).abs() < 1e-6));

    // Deafen: silence, and the rings are emptied, not played later.
    ctl.set_deafened(true);
    a.push(&vec![1_000; PRIME]);
    assert!(pull(&m).iter().all(|s| *s == 0.0));
    ctl.set_deafened(false);
    assert!(pull(&m).iter().all(|s| *s == 0.0), "deafened audio is gone");
    a.push(&vec![1_000; PRIME]);
    assert!(pull(&m).iter().any(|s| *s != 0.0));
}

#[test]
fn stereo_devices_get_the_mix_on_the_front_pair_only() {
    let (m, mut ctl) = mixer();
    let mut a = ctl.add(None);
    a.push(&vec![8_000; PRIME]);
    let mut out = vec![0.0; FRAME * 4];
    m.render(&mut out, 4);
    for f in out.as_chunks::<4>().0 {
        assert!((f[0] - level(8_000)).abs() < 1e-6);
        assert!((f[1] - level(8_000)).abs() < 1e-6);
        assert_eq!((f[2], f[3]), (0.0, 0.0));
    }
}

/// Headline edge case 2: a track ends while the output callback reads its
/// ring (reader gone, ring half-read, then removed). Nothing panics, the
/// lane is freed for the next track, and the spent ring is handed back.
#[test]
fn a_track_ending_while_its_ring_is_read_frees_its_lane() {
    let (m, mut ctl) = mixer();
    let mut a = ctl.add(Some(uid(1)));
    let key = a.key();
    a.push(&vec![3_000; PRIME + FRAME / 2]);
    pull(&m);
    pull(&m);
    // The reader task is aborted: its end of the ring goes away mid-stream.
    drop(a);
    pull(&m);
    let out = pull(&m);
    assert!(out.iter().take(FRAME / 2).all(|s| *s != 0.0));
    assert!(out.iter().skip(FRAME / 2).all(|s| *s == 0.0));
    pull(&m);
    m.with(|mx| assert_eq!(mx.lanes(), 1));
    // The track's removal reaches the callback on its next period.
    ctl.remove(key);
    pull(&m);
    m.with(|mx| assert_eq!(mx.lanes(), 0));
    // Every lane can be used again, past the bound too.
    let mut feeds: Vec<_> = (0..MAX_LANES + 1).map(|_| ctl.add(None)).collect();
    pull(&m);
    m.with(|mx| assert_eq!(mx.lanes(), MAX_LANES));
    for f in &mut feeds {
        f.push(&[1]);
    }
}

// ── Scripted device host ────────────────────────────────────────────────────

struct OpenIn {
    serial: u64,
    device: DeviceId,
    data: InputCallback,
    failed: Arc<AtomicBool>,
}

struct OpenOut {
    serial: u64,
    device: DeviceId,
    data: OutputCallback,
    failed: Arc<AtomicBool>,
}

#[derive(Default)]
struct Rig {
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    /// Devices whose streams do not open.
    refuse: HashSet<DeviceId>,
    input: Option<OpenIn>,
    output: Option<OpenOut>,
    /// Every open, in order.
    opened: Vec<(Direction, String)>,
}

type SharedRig = Arc<Mutex<Rig>>;

fn device(id: &str, kind: DeviceKind, is_default: bool) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(Arc::from(id)),
        name: Arc::from(id),
        kind,
        is_default,
    }
}

fn id(s: &str) -> DeviceId {
    DeviceId(Arc::from(s))
}

static SERIAL: AtomicU64 = AtomicU64::new(1);

/// Dropping it closes the scripted stream.
struct Closes {
    rig: SharedRig,
    direction: Direction,
    serial: u64,
}

impl Drop for Closes {
    fn drop(&mut self) {
        let mut rig = self.rig.lock().unwrap();
        match self.direction {
            Direction::Input => {
                if rig.input.as_ref().is_some_and(|o| o.serial == self.serial) {
                    rig.input = None;
                }
            }
            Direction::Output => {
                if rig.output.as_ref().is_some_and(|o| o.serial == self.serial) {
                    rig.output = None;
                }
            }
        }
    }
}

struct FakeHost(SharedRig);

impl Backend for FakeHost {
    fn list(&mut self, direction: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
        let rig = self.0.lock().unwrap();
        Ok(match direction {
            Direction::Input => rig.inputs.clone(),
            Direction::Output => rig.outputs.clone(),
        })
    }

    fn open_input(
        &mut self,
        id: &DeviceId,
        data: InputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError> {
        let mut rig = self.0.lock().unwrap();
        if rig.refuse.contains(id) || !rig.inputs.iter().any(|d| d.id == *id) {
            return Err(BackendError("refused".into()));
        }
        let serial = SERIAL.fetch_add(1, Ordering::SeqCst);
        rig.opened.push((Direction::Input, id.0.to_string()));
        rig.input = Some(OpenIn {
            serial,
            device: id.clone(),
            data,
            failed,
        });
        Ok(Box::new(Closes {
            rig: self.0.clone(),
            direction: Direction::Input,
            serial,
        }))
    }

    fn open_output(
        &mut self,
        id: &DeviceId,
        data: OutputCallback,
        failed: Arc<AtomicBool>,
    ) -> Result<OpenStream, BackendError> {
        let mut rig = self.0.lock().unwrap();
        if rig.refuse.contains(id) || !rig.outputs.iter().any(|d| d.id == *id) {
            return Err(BackendError("refused".into()));
        }
        let serial = SERIAL.fetch_add(1, Ordering::SeqCst);
        rig.opened.push((Direction::Output, id.0.to_string()));
        rig.output = Some(OpenOut {
            serial,
            device: id.clone(),
            data,
            failed,
        });
        Ok(Box::new(Closes {
            rig: self.0.clone(),
            direction: Direction::Output,
            serial,
        }))
    }
}

/// Records every frame it is handed.
#[derive(Default)]
struct Frames(Mutex<Vec<Vec<i16>>>);

impl FrameSink for Frames {
    fn capture(&self, frame: &[i16; FRAME]) {
        self.0.lock().unwrap().push(frame.to_vec());
    }
}

impl Frames {
    fn count(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

/// A gate that is open on loud frames.
struct LoudGate;

impl CaptureStage for LoudGate {
    fn process(&mut self, frame: &mut [i16; FRAME]) -> Option<bool> {
        Some(frame.iter().any(|s| s.unsigned_abs() > 10_000))
    }
}

fn rig() -> SharedRig {
    Arc::new(Mutex::new(Rig {
        inputs: vec![
            device("mic-1", DeviceKind::AudioInput, true),
            device("mic-2", DeviceKind::AudioInput, false),
        ],
        outputs: vec![
            device("spk-1", DeviceKind::AudioOutput, true),
            device("spk-2", DeviceKind::AudioOutput, false),
        ],
        ..Rig::default()
    }))
}

fn audio(rig: &SharedRig) -> SystemAudio {
    let host = rig.clone();
    SystemAudio::with_backend(
        Box::new(move || Box::new(FakeHost(host)) as Box<dyn Backend>),
        Arc::new(|| Box::new(LoudGate)),
    )
}

/// Waits (real time, the device thread runs on its own) for `cond`.
fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::park_timeout(Duration::from_millis(5));
    }
}

fn open_input(rig: &SharedRig) -> Option<String> {
    rig.lock()
        .unwrap()
        .input
        .as_ref()
        .map(|o| o.device.0.to_string())
}

fn open_output(rig: &SharedRig) -> Option<String> {
    rig.lock()
        .unwrap()
        .output
        .as_ref()
        .map(|o| o.device.0.to_string())
}

/// Feeds the open input stream `frames` interleaved stereo frames; false
/// when no input stream is open.
fn speak(rig: &SharedRig, frames: usize, value: f32) -> bool {
    let data = vec![value; frames * 2];
    let mut rig = rig.lock().unwrap();
    let Some(input) = rig.input.as_mut() else {
        return false;
    };
    (input.data)(&data, 2);
    true
}

fn start(rig: &SharedRig) -> (SystemAudio, Arc<Frames>) {
    let a = audio(rig);
    let frames = Arc::new(Frames::default());
    a.start_call();
    a.attach_microphone(Some(frames.clone()));
    wait_until("capture and playout open", || {
        open_input(rig).is_some() && open_output(rig).is_some()
    });
    (a, frames)
}

// ── Capture and devices ─────────────────────────────────────────────────────

#[test]
fn capture_sends_whole_mono_frames_and_a_mute_stops_them_at_once() {
    let rig = rig();
    let (a, frames) = start(&rig);
    assert_eq!(open_input(&rig).as_deref(), Some("mic-1"));
    assert_eq!(open_output(&rig).as_deref(), Some("spk-1"));
    // Odd-sized device callbacks still make whole frames.
    for size in [100, 333, 7, 520] {
        assert!(speak(&rig, size, 0.25));
    }
    wait_until("two frames", || frames.count() == 2);
    let sent = frames.0.lock().unwrap().clone();
    assert!(sent.iter().all(|f| f.len() == FRAME));
    assert!(sent.iter().flatten().all(|s| *s == 8192));

    a.set_muted(true);
    // Whatever the device still delivers before it closes is not sent.
    speak(&rig, FRAME * 3, 0.25);
    wait_until("capture closed", || open_input(&rig).is_none());
    assert_eq!(frames.count(), 2);
    assert!(open_output(&rig).is_some(), "muting keeps playout");

    a.set_muted(false);
    wait_until("capture open again", || open_input(&rig).is_some());
    assert!(speak(&rig, FRAME, 0.25));
    wait_until("a frame after the unmute", || frames.count() == 3);
}

#[test]
fn the_gate_verdict_reaches_the_engine_on_change_only() {
    let rig = rig();
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    assert!(a.take_events().is_none());
    let frames = Arc::new(Frames::default());
    a.start_call();
    a.attach_microphone(Some(frames.clone()));
    wait_until("capture open", || open_input(&rig).is_some());
    assert!(speak(&rig, FRAME * 2, 0.5));
    assert!(speak(&rig, FRAME, 0.0));
    wait_until("three frames", || frames.count() == 3);
    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        seen.push(e);
    }
    assert_eq!(
        seen,
        [AudioEvent::Ring(Some(true)), AudioEvent::Ring(Some(false))]
    );
}

#[test]
fn a_chosen_device_is_used_and_a_missing_one_falls_back_to_the_default() {
    let rig = rig();
    let a = audio(&rig);
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        output: Some(id("gone")),
        camera: None,
    });
    a.start_call();
    a.attach_microphone(Some(Arc::new(Frames::default())));
    wait_until("streams open", || {
        open_input(&rig).is_some() && open_output(&rig).is_some()
    });
    assert_eq!(open_input(&rig).as_deref(), Some("mic-2"));
    assert_eq!(open_output(&rig).as_deref(), Some("spk-1"));
    let listed = a.devices();
    assert_eq!(listed.len(), 4);
    assert!(
        listed
            .iter()
            .any(|d| d.is_default && d.kind == DeviceKind::AudioInput)
    );

    // A new choice moves the running stream.
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        output: Some(id("spk-2")),
        camera: None,
    });
    wait_until("output moved", || {
        open_output(&rig).as_deref() == Some("spk-2")
    });
}

/// Headline edge case 1: the device in use vanishes mid-call. Its stream
/// reports an error; the device thread reopens on the default, without a
/// panic, and capture and playout carry on there.
#[test]
fn a_device_that_errors_mid_call_falls_back_to_the_default() {
    let rig = rig();
    let a = audio(&rig);
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        output: Some(id("spk-2")),
        camera: None,
    });
    let frames = Arc::new(Frames::default());
    a.start_call();
    a.attach_microphone(Some(frames.clone()));
    wait_until("streams open", || {
        open_input(&rig).as_deref() == Some("mic-2")
            && open_output(&rig).as_deref() == Some("spk-2")
    });
    // Unplugged: gone from the lists, both streams report an error.
    {
        let mut r = rig.lock().unwrap();
        r.inputs.retain(|d| d.id.0.as_ref() != "mic-2");
        r.outputs.retain(|d| d.id.0.as_ref() != "spk-2");
        r.input
            .as_ref()
            .unwrap()
            .failed
            .store(true, Ordering::SeqCst);
        r.output
            .as_ref()
            .unwrap()
            .failed
            .store(true, Ordering::SeqCst);
    }
    wait_until("fallback streams", || {
        open_input(&rig).as_deref() == Some("mic-1")
            && open_output(&rig).as_deref() == Some("spk-1")
    });
    assert!(speak(&rig, FRAME, 0.1));
    wait_until("capture continues", || frames.count() == 1);

    // Plugged back in: the chosen device is followed again.
    rig.lock()
        .unwrap()
        .inputs
        .push(device("mic-2", DeviceKind::AudioInput, false));
    wait_until("back on the chosen mic", || {
        open_input(&rig).as_deref() == Some("mic-2")
    });
    drop(a);
    assert!(open_input(&rig).is_none() && open_output(&rig).is_none());
}

#[test]
fn no_device_that_opens_is_reported_once_and_retried() {
    let rig = rig();
    {
        let mut r = rig.lock().unwrap();
        r.refuse.insert(id("spk-1"));
        r.refuse.insert(id("spk-2"));
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call();
    wait_until("a failure report", || {
        matches!(
            events.try_recv(),
            Ok(AudioEvent::DeviceFailed(DeviceKind::AudioOutput))
        )
    });
    rig.lock().unwrap().refuse.clear();
    wait_until("output opens once possible", || open_output(&rig).is_some());
    assert!(events.try_recv().is_err(), "reported once");
}

#[test]
fn the_call_end_closes_everything_and_forgets_volumes() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    a.set_volume(uid(1), PeerVolume::new(0));
    a.end_call();
    wait_until("streams closed", || {
        open_input(&rig).is_none() && open_output(&rig).is_none()
    });
    // A track of the next call plays at unity.
    let mut feed = a.add_peer(Some(uid(1))).unwrap();
    feed.push(&vec![1_000; PRIME]);
    let out = pull(a.mixer());
    assert!(out.iter().all(|s| (*s - level(1_000)).abs() < 1e-6));
}

#[test]
fn playout_renders_the_mixer_into_the_open_output() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let mut feed = a.add_peer(Some(uid(3))).unwrap();
    feed.push(&vec![4_000; PRIME]);
    let mut out = vec![0.0; FRAME * 2];
    {
        let mut r = rig.lock().unwrap();
        let o = r.output.as_mut().unwrap();
        (o.data)(&mut out, 2);
    }
    assert!(out.iter().all(|s| (*s - level(4_000)).abs() < 1e-6));
    a.set_deafened(true);
    let mut out = vec![1.0; FRAME * 2];
    {
        let mut r = rig.lock().unwrap();
        let o = r.output.as_mut().unwrap();
        (o.data)(&mut out, 2);
    }
    assert!(out.iter().all(|s| *s == 0.0));
}
