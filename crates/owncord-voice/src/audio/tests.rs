//! The audio path against a scripted device host (no audio device in CI).

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use owncord_proto::UserId;
use owncord_voice_api::{
    AudioProcessing, DeviceId, DeviceInfo, DeviceKind, DeviceReport, DeviceSelection, DeviceStatus,
    PeerVolume, Sensitivity, TalkGate,
};

use super::backend::{
    Backend, BackendError, Direction, Fault, InputCallback, InputFactory, OpenStream,
    OutputCallback, StreamHealth,
};
use super::capture::{CaptureShared, CaptureStage, FrameSink, PassThrough, Sender};
use super::frames::{
    CHECK_EVERY, FOLLOW_EVERY, FRAME, Framer, MAX_QUEUED, PEER_RING, PLAYED_RING, PRIME, TRIM_AFTER,
};
use super::mixer::{MAX_LANES, Sound, mixer};
use super::process::{Processing, Processor};
use super::system::{MAX_BREAKS, REFUSE_EXPIRY};
use super::{AudioEvent, AudioIo, SystemAudio};

const MUSIC: Sound = Sound::Shared(owncord_voice_api::SharedSound::Music);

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
    let (m, mut ctl, _) = mixer();
    let mut feed = ctl.add(Some(uid(1)), Sound::Voice);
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
    let (m, mut ctl, _) = mixer();
    let mut feed = ctl.add(None, Sound::Voice);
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

/// `frames` stereo frames with these two samples.
fn stereo(left: i16, right: i16, frames: usize) -> Vec<i16> {
    [left, right].repeat(frames)
}

#[test]
fn stereo_sound_keeps_its_sides_and_its_own_volume() {
    let (m, mut ctl, mut played) = mixer();
    ctl.set_gain(uid(1), MUSIC, 0.5);
    let mut music = ctl.add(Some(uid(1)), MUSIC);
    let mut voice = ctl.add(Some(uid(1)), Sound::Voice);
    music.push(&stereo(8_000, 2_000, PRIME));
    voice.push(&vec![1_000; PRIME]);
    let mut out = vec![0.0; FRAME * 2];
    m.render(&mut out, 2);
    for frame in out.as_chunks::<2>().0 {
        assert!((frame[0] - level(5_000)).abs() < 1e-6, "{frame:?}");
        assert!((frame[1] - level(2_000)).abs() < 1e-6, "{frame:?}");
    }
    // The echo canceller hears both sides.
    assert_eq!(played.pop(), Ok(3_500));
    // One speaker plays both sides too.
    let out = pull(&m);
    assert!(out.iter().all(|s| (*s - level(3_500)).abs() < 1e-6));
}

#[test]
fn a_full_stereo_ring_never_swaps_left_and_right() {
    let (m, mut ctl, _) = mixer();
    let mut music = ctl.add(None, MUSIC);
    assert_eq!(music.push(&stereo(3_000, 1_000, PEER_RING - 1)), 0);
    // Room for one frame, not for the half one after it.
    assert_eq!(music.push(&[3_000, 1_000, 3_000]), 1);
    assert_eq!(music.push(&[3_000]), 1);
    for _ in 0..5 {
        let mut out = vec![0.0; FRAME * 2];
        m.render(&mut out, 2);
        for frame in out.as_chunks::<2>().0 {
            assert!((frame[0] - level(3_000)).abs() < 1e-6, "{frame:?}");
        }
        music.push(&stereo(3_000, 1_000, FRAME));
    }
}

#[test]
fn a_full_ring_drops_the_newest_audio_when_nothing_plays() {
    let (_m, mut ctl, _) = mixer();
    let mut feed = ctl.add(None, Sound::Voice);
    assert_eq!(feed.push(&vec![1; PEER_RING]), 0);
    assert_eq!(feed.push(&[1; 10]), 10);
}

#[test]
fn a_backlog_that_stays_two_seconds_is_trimmed_to_the_prime() {
    let (m, mut ctl, _) = mixer();
    let mut feed = ctl.add(None, Sound::Voice);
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
    let (m2, mut ctl2, _) = mixer();
    let mut feed2 = ctl2.add(None, Sound::Voice);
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
    let (m, mut ctl, _) = mixer();
    ctl.set_gain(uid(1), Sound::Voice, 0.5);
    let mut a = ctl.add(Some(uid(1)), Sound::Voice);
    let mut b = ctl.add(Some(uid(2)), Sound::Voice);
    a.push(&vec![10_000; PRIME]);
    b.push(&vec![2_000; PRIME]);
    let out = pull(&m);
    let want = level(10_000) * 0.5 + level(2_000);
    assert!(out.iter().all(|s| (*s - want).abs() < 1e-6), "{}", out[0]);

    // A peer at 0 % is muted locally; its ring keeps draining.
    ctl.set_gain(uid(2), Sound::Voice, 0.0);
    let out = pull(&m);
    assert!(out.iter().all(|s| (*s - level(10_000) * 0.5).abs() < 1e-6));

    // 200 % doubles.
    ctl.set_gain(uid(1), Sound::Voice, 2.0);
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
    let (m, mut ctl, _) = mixer();
    let mut a = ctl.add(None, Sound::Voice);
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
    let (m, mut ctl, _) = mixer();
    let mut a = ctl.add(Some(uid(1)), Sound::Voice);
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
    let mut feeds: Vec<_> = (0..MAX_LANES + 1)
        .map(|_| ctl.add(None, Sound::Voice))
        .collect();
    pull(&m);
    m.with(|mx| assert_eq!(mx.lanes(), MAX_LANES));
    for f in &mut feeds {
        f.push(&[1]);
    }
}

/// No output plays, so nothing drains the command ring: what does not fit
/// waits on the control side, folded, and none of it is lost.
#[test]
fn mixer_commands_wait_while_no_output_plays_and_none_is_lost() {
    let (m, mut ctl, _) = mixer();
    let mut feeds: Vec<_> = (0..MAX_LANES)
        .map(|n| ctl.add(Some(uid(n as i64 + 1)), Sound::Voice))
        .collect();
    // 200 adds, then gains far past the ring's room.
    for round in 0..10 {
        for n in 0..MAX_LANES {
            ctl.set_gain(
                uid(n as i64 + 1),
                Sound::Voice,
                if round == 9 { 0.5 } else { 2.0 },
            );
        }
    }
    // Two tracks end while their adds may still be waiting.
    let gone = [feeds.remove(0).key(), feeds.remove(0).key()];
    for key in gone {
        ctl.remove(key);
    }
    assert!(
        ctl.pending() <= MAX_LANES * 2 + 2,
        "folded: {}",
        ctl.pending()
    );
    // The device opens: the callback drains the ring, the control side
    // sends the rest as room appears.
    while ctl.pending() > 0 {
        pull(&m);
        ctl.flush();
    }
    pull(&m);
    m.with(|mx| assert_eq!(mx.lanes(), MAX_LANES - 2));
    for f in &mut feeds {
        f.push(&vec![100; PRIME]);
    }
    let out = pull(&m);
    let want = level(100) * 0.5 * (MAX_LANES - 2) as f32;
    assert!((out[0] - want).abs() < 1e-3, "{} vs {want}", out[0]);
}

/// The output volume scales everything played, and the echo canceller hears
/// what the device was handed, after every gain and as silence when deafened.
#[test]
fn the_output_volume_scales_the_mix_and_what_was_played_is_kept_for_echo() {
    let (m, mut ctl, mut played) = mixer();
    ctl.set_master(0.5);
    ctl.set_gain(uid(1), Sound::Voice, 0.5);
    let mut feed = ctl.add(Some(uid(1)), Sound::Voice);
    feed.push(&vec![8_000; PRIME]);
    let mut out = vec![0.0; FRAME * 2];
    m.render(&mut out, 2);
    assert!((out[0] - level(2_000)).abs() < 1e-4, "{}", out[0]);
    assert_eq!(played.slots(), FRAME);
    assert_eq!(played.pop(), Ok(2_000));
    ctl.set_deafened(true);
    while played.pop().is_ok() {}
    m.render(&mut out, 2);
    assert_eq!(played.pop(), Ok(0));
    // The end of a call keeps the volume for the next one.
    ctl.reset();
    let mut feed = ctl.add(Some(uid(1)), Sound::Voice);
    feed.push(&vec![8_000; PRIME]);
    m.render(&mut out, 2);
    assert!((out[0] - level(4_000)).abs() < 1e-4, "{}", out[0]);
    // Nobody reads it: the ring fills and the callback goes on.
    for _ in 0..100 {
        m.render(&mut out, 2);
    }
    assert_eq!(played.slots(), PLAYED_RING);
}

// ── Scripted device host ────────────────────────────────────────────────────

struct OpenIn {
    serial: u64,
    device: DeviceId,
    data: InputCallback,
    health: Arc<StreamHealth>,
}

struct OpenOut {
    serial: u64,
    device: DeviceId,
    data: OutputCallback,
    health: Arc<StreamHealth>,
}

#[derive(Default)]
struct Rig {
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    /// Devices whose streams do not open.
    refuse: HashSet<DeviceId>,
    /// The capture rate the host opens at (`None`: 48 kHz).
    input_rate: Option<u32>,
    /// The sound server restarted: every stream open before is dead.
    renewed: bool,
    /// Listing devices panics (the device thread ends).
    panic_on_list: bool,
    /// The next capture stream does not start: it fails once this is told to.
    input_hangs: Option<std::sync::mpsc::Receiver<()>>,
    input: Option<OpenIn>,
    output: Option<OpenOut>,
    /// Every open, in order.
    opened: Vec<(Direction, String)>,
    /// Every attempt to open, refused ones too.
    tried: Vec<(Direction, String)>,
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
        if rig.panic_on_list {
            drop(rig);
            panic!("scripted host failure");
        }
        Ok(match direction {
            Direction::Input => rig.inputs.clone(),
            Direction::Output => rig.outputs.clone(),
        })
    }

    fn renewed(&mut self) -> bool {
        std::mem::take(&mut self.0.lock().unwrap().renewed)
    }

    fn open_input(
        &mut self,
        id: &DeviceId,
        data: InputFactory<'_>,
        health: Arc<StreamHealth>,
    ) -> Result<OpenStream, BackendError> {
        let mut rig = self.0.lock().unwrap();
        rig.tried.push((Direction::Input, id.0.to_string()));
        if let Some(given_up) = rig.input_hangs.take() {
            drop(rig);
            let _ = given_up.recv();
            return Err(BackendError("no first sound".into()));
        }
        if rig.refuse.contains(id) || !rig.inputs.iter().any(|d| d.id == *id) {
            return Err(BackendError("refused".into()));
        }
        let data = data(rig.input_rate.unwrap_or(48_000))?;
        let serial = SERIAL.fetch_add(1, Ordering::SeqCst);
        rig.opened.push((Direction::Input, id.0.to_string()));
        rig.input = Some(OpenIn {
            serial,
            device: id.clone(),
            data,
            health,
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
        health: Arc<StreamHealth>,
    ) -> Result<OpenStream, BackendError> {
        let mut rig = self.0.lock().unwrap();
        rig.tried.push((Direction::Output, id.0.to_string()));
        if rig.refuse.contains(id) || !rig.outputs.iter().any(|d| d.id == *id) {
            return Err(BackendError("refused".into()));
        }
        let serial = SERIAL.fetch_add(1, Ordering::SeqCst);
        rig.opened.push((Direction::Output, id.0.to_string()));
        rig.output = Some(OpenOut {
            serial,
            device: id.clone(),
            data,
            health,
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
        Arc::new(move || Box::new(FakeHost(host.clone())) as Box<dyn Backend>),
        Arc::new(|_| Box::new(LoudGate)),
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
    a.start_call(1);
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

/// G-382: what the device delivers while muted is never queued, so a sender
/// that drains its ring only after the unmute has nothing to send.
#[test]
fn samples_delivered_while_muted_are_not_sent_after_the_unmute() {
    let (events, _keep) = tokio::sync::mpsc::channel(8);
    // The sender builds its stage before its first drain: holding it there
    // makes the sender drain only after the unmute, every run.
    let hold = Arc::new(std::sync::Barrier::new(2));
    let (_m, _ctl, played) = mixer();
    let shared = Arc::new(CaptureShared::new(
        events,
        {
            let hold = hold.clone();
            Arc::new(move |_| {
                hold.wait();
                Box::new(PassThrough) as Box<dyn CaptureStage>
            })
        },
        Arc::new(Processing::new(played)),
    ));
    let frames = Arc::new(Frames::default());
    shared.set_sink(Some(frames.clone()));
    shared.set_muted(true);
    let (sender, mut front) = Sender::start(&shared, 48_000).unwrap();
    front.on_input(&vec![0.25; FRAME * 2 * 3], 2);
    shared.set_muted(false);
    hold.wait();
    // Unmuted audio still flows once the sender runs.
    front.on_input(&vec![0.25; FRAME * 2], 2);
    wait_until("the frame after the unmute", || frames.count() >= 1);
    drop(sender);
    assert_eq!(frames.count(), 1, "nothing from the mute was sent");
}

/// Holds each frame back by one, as the voice gate's lookahead does, and
/// counts the frames it took.
struct Late([i16; FRAME], Arc<AtomicU64>);

impl CaptureStage for Late {
    fn process(&mut self, frame: &mut [i16; FRAME]) -> Option<bool> {
        std::mem::swap(&mut self.0, frame);
        self.1.fetch_add(1, Ordering::SeqCst);
        None
    }

    fn sending_starts(&mut self) {
        self.0 = [0; FRAME];
    }
}

/// What a stage held back from before sending started is never sent.
#[test]
fn a_held_back_frame_from_before_sending_is_dropped() {
    let (events, _keep) = tokio::sync::mpsc::channel(8);
    let (_m, _ctl, played) = mixer();
    let taken = Arc::new(AtomicU64::new(0));
    let shared = Arc::new(CaptureShared::new(
        events,
        {
            let taken = taken.clone();
            Arc::new(move |_| Box::new(Late([0; FRAME], taken.clone())) as Box<dyn CaptureStage>)
        },
        Arc::new(Processing::new(played)),
    ));
    let (sender, mut front) = Sender::start(&shared, 48_000).unwrap();
    front.on_input(&vec![0.5; FRAME * 2], 2);
    wait_until("the frame taken", || taken.load(Ordering::SeqCst) == 1);
    let frames = Arc::new(Frames::default());
    shared.set_sink(Some(frames.clone()));
    front.on_input(&vec![0.25; FRAME * 4], 2);
    wait_until("two frames", || frames.count() == 2);
    drop(sender);
    let first: Vec<i16> = frames.0.lock().unwrap().iter().map(|f| f[0]).collect();
    assert_eq!(first, [0, 8192]);
}

/// The push-to-talk key goes up while muted: the stream that goes on after
/// the unmute sends silence, within the release delay too.
#[test]
fn a_key_released_while_muted_sends_nothing_after_the_unmute() {
    let (events, _keep) = tokio::sync::mpsc::channel(8);
    let (_m, _ctl, played) = mixer();
    let processing = Arc::new(Processing::new(played));
    processing.set(AudioProcessing {
        echo_cancellation: false,
        noise_suppression: false,
        auto_gain: false,
        sensitivity: Sensitivity::Manual(100),
        ..AudioProcessing::default()
    });
    processing.set_talk(TalkGate::Held);
    let shared = Arc::new(CaptureShared::new(
        events,
        Arc::new(|p| Box::new(Processor::new(p.clone())) as Box<dyn CaptureStage>),
        processing.clone(),
    ));
    let frames = Arc::new(Frames::default());
    shared.set_sink(Some(frames.clone()));
    let (sender, mut front) = Sender::start(&shared, 48_000).unwrap();
    let noisy: Vec<f32> = (0_u8..=255)
        .cycle()
        .take(FRAME * 2 * 2)
        .map(|n| f32::from(n) / 512.0)
        .collect();
    front.on_input(&noisy, 2);
    wait_until("two frames", || frames.count() == 2);
    assert!(frames.0.lock().unwrap().iter().flatten().any(|s| *s != 0));
    shared.set_muted(true);
    processing.set_talk(TalkGate::Released { delay_ms: 2_000 });
    front.on_input(&noisy, 2);
    shared.set_muted(false);
    front.on_input(&noisy, 2);
    wait_until("two frames after the unmute", || frames.count() == 4);
    drop(sender);
    let sent = frames.0.lock().unwrap();
    assert!(sent.iter().skip(2).flatten().all(|s| *s == 0));
}

#[test]
fn the_gate_verdict_reaches_the_engine_on_change_only() {
    let rig = rig();
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    assert!(a.take_events().is_none());
    let frames = Arc::new(Frames::default());
    a.start_call(1);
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
    a.start_call(1);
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
    let mut events = a.take_events().unwrap();
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        output: Some(id("spk-2")),
        camera: None,
    });
    let frames = Arc::new(Frames::default());
    a.start_call(1);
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
        r.input.as_ref().unwrap().health.report(Fault::Fatal);
        r.output.as_ref().unwrap().health.report(Fault::Fatal);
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
    // Losing the chosen devices is told as a switch, once per lane; going
    // back to the chosen one is not a loss.
    let mut switched = Vec::new();
    while let Ok(e) = events.try_recv() {
        if matches!(e, AudioEvent::Device { .. }) {
            switched.push(e);
        }
    }
    assert_eq!(switched.len(), 2, "{switched:?}");
    assert!(switched.iter().all(|e| matches!(
        e,
        AudioEvent::Device {
            report: DeviceReport {
                status: DeviceStatus::Switched,
                ..
            },
            ..
        }
    )));
    drop(a);
    assert!(open_input(&rig).is_none() && open_output(&rig).is_none());
}

/// The chosen microphone is unplugged and its stream says nothing, as a sound
/// server moves it to another one: told, also when it went while muted. A
/// device the user goes on with by choice is not.
#[test]
fn an_unplugged_microphone_is_told_when_its_stream_reports_nothing() {
    let choose = |a: &SystemAudio, input: &str| {
        a.select(&DeviceSelection {
            input: Some(id(input)),
            ..DeviceSelection::default()
        });
    };
    for muted in [false, true] {
        let rig = rig();
        let a = audio(&rig);
        let mut events = a.take_events().unwrap();
        choose(&a, "mic-2");
        a.start_call(1);
        a.attach_microphone(Some(Arc::new(Frames::default())));
        let on = |mic: &str| wait_until(mic, || open_input(&rig).as_deref() == Some(mic));
        on("mic-2");
        a.set_muted(muted);
        if muted {
            wait_until("closed", || open_input(&rig).is_none());
        }
        let unplug = |mic: &str| rig.lock().unwrap().inputs.retain(|d| d.id != id(mic));
        unplug("mic-2");
        a.listed_devices();
        a.set_muted(false);
        on("mic-1");
        let mut told = None;
        wait_until("the report", || {
            told = events.try_recv().ok();
            told.is_some()
        });
        let report = DeviceReport {
            kind: DeviceKind::AudioInput,
            status: DeviceStatus::Switched,
        };
        assert_eq!(told, Some(AudioEvent::Device { call: 1, report }));
        let mic = |name| device(name, DeviceKind::AudioInput, false);
        rig.lock()
            .unwrap()
            .inputs
            .extend([mic("mic-3"), mic("mic-4")]);
        choose(&a, "mic-3");
        on("mic-3");
        unplug("mic-3");
        choose(&a, "mic-4");
        on("mic-4");
        std::thread::park_timeout(CHECK_EVERY);
        assert!(events.try_recv().is_err(), "chosen, not lost: {muted}");
    }
}

/// No device opens at first: each is tried once, the call is told once,
/// and with nothing playing the devices are tried again after
/// [`REFUSE_EXPIRY`], not on every turn.
#[test]
fn no_device_that_opens_is_reported_once_and_tried_again_after_the_expiry() {
    let rig = rig();
    {
        let mut r = rig.lock().unwrap();
        r.refuse.insert(id("spk-1"));
        r.refuse.insert(id("spk-2"));
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    let started = Instant::now();
    wait_until("a failure report", || {
        matches!(
            events.try_recv(),
            Ok(AudioEvent::Device {
                report: DeviceReport {
                    kind: DeviceKind::AudioOutput,
                    status: DeviceStatus::Failed
                },
                ..
            })
        )
    });
    let tries = || {
        rig.lock()
            .unwrap()
            .tried
            .iter()
            .filter(|(d, _)| *d == Direction::Output)
            .count()
    };
    assert_eq!(tries(), 2, "each device tried once");
    std::thread::park_timeout(REFUSE_EXPIRY / 2);
    if started.elapsed() < REFUSE_EXPIRY {
        assert_eq!(tries(), 2, "not tried again before the expiry");
    }
    wait_until("tried again", || tries() >= 4);
    assert!(started.elapsed() >= REFUSE_EXPIRY);
    assert!(open_output(&rig).is_none());
    assert!(events.try_recv().is_err(), "reported once");
}

/// The only microphone takes the stream and sends nothing, until its start is
/// given up: the call is heard meanwhile, the failure is told, and another
/// microphone that is chosen then opens.
#[test]
fn a_microphone_that_does_not_start_holds_up_neither_playout_nor_the_next_choice() {
    let rig = rig();
    let (give_up, hangs) = std::sync::mpsc::sync_channel(1);
    {
        let mut r = rig.lock().unwrap();
        r.inputs.truncate(1);
        r.input_hangs = Some(hangs);
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.attach_microphone(Some(Arc::new(Frames::default())));
    a.start_call(1);
    wait_until("the microphone tried", || {
        rig.lock().unwrap().input_hangs.is_none()
    });
    let heard = open_output(&rig);
    give_up.send(()).unwrap();
    assert_eq!(heard.as_deref(), Some("spk-1"), "meanwhile");
    let mut told = None;
    wait_until("the report", || {
        told = events.try_recv().ok();
        told.is_some()
    });
    let report = DeviceReport {
        kind: DeviceKind::AudioInput,
        status: DeviceStatus::Failed,
    };
    assert_eq!(told, Some(AudioEvent::Device { call: 1, report }));
    let other = device("mic-2", DeviceKind::AudioInput, false);
    rig.lock().unwrap().inputs.push(other);
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        ..DeviceSelection::default()
    });
    wait_until("the other one", || {
        open_input(&rig).as_deref() == Some("mic-2")
    });
}

/// Every device fails briefly as the call starts (sound server not ready):
/// both lanes recover on their own, without a replug or a new choice.
#[test]
fn a_brief_failure_of_every_device_at_call_start_recovers_on_its_own() {
    let rig = rig();
    {
        let mut r = rig.lock().unwrap();
        for d in ["mic-1", "mic-2", "spk-1", "spk-2"] {
            r.refuse.insert(id(d));
        }
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    let frames = Arc::new(Frames::default());
    a.start_call(1);
    a.attach_microphone(Some(frames.clone()));
    wait_until("every device tried", || {
        let r = rig.lock().unwrap();
        r.tried.len() >= 4 && r.opened.is_empty()
    });
    rig.lock().unwrap().refuse.clear();
    wait_until("both lanes open", || {
        open_input(&rig).is_some() && open_output(&rig).is_some()
    });
    assert_eq!(open_input(&rig).as_deref(), Some("mic-1"));
    assert_eq!(open_output(&rig).as_deref(), Some("spk-1"));
    let mut seen = Vec::new();
    while let Ok(e) = events.try_recv() {
        seen.push(e);
    }
    assert_eq!(
        seen.iter()
            .filter(|e| matches!(
                e,
                AudioEvent::Device {
                    report: DeviceReport {
                        status: DeviceStatus::Failed,
                        ..
                    },
                    ..
                }
            ))
            .count(),
        2,
        "one report per lane: {seen:?}"
    );
    // Once both have run for a while, both are reported working.
    let mut working = seen.len() - 2;
    wait_until("both reported working", || {
        while let Ok(e) = events.try_recv() {
            assert!(
                matches!(
                    e,
                    AudioEvent::Device {
                        report: DeviceReport {
                            status: DeviceStatus::Working,
                            ..
                        },
                        ..
                    }
                ),
                "{e:?}"
            );
            working += 1;
        }
        working == 2
    });
}

/// The chosen output does not open while the default already plays: the
/// fallback is the stream that is open, so no second stream is opened.
#[test]
fn a_chosen_output_that_does_not_open_keeps_the_playing_stream() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let first = rig.lock().unwrap().output.as_ref().unwrap().serial;
    rig.lock().unwrap().refuse.insert(id("spk-2"));
    a.select(&DeviceSelection {
        input: None,
        output: Some(id("spk-2")),
        camera: None,
    });
    wait_until("spk-2 tried", || {
        rig.lock().unwrap().tried.iter().any(|(_, d)| d == "spk-2")
    });
    std::thread::park_timeout(CHECK_EVERY * 2);
    let r = rig.lock().unwrap();
    assert_eq!(r.output.as_ref().unwrap().serial, first, "same stream");
    let spk1 = r.opened.iter().filter(|(_, d)| d == "spk-1").count();
    assert_eq!(spk1, 1, "the default was not opened twice");
}

/// A chosen device that does not open is not opened again on each follow
/// period while the default plays.
#[test]
fn a_chosen_device_that_does_not_open_is_not_retried_every_follow_period() {
    let rig = rig();
    rig.lock().unwrap().refuse.insert(id("spk-2"));
    let a = audio(&rig);
    a.select(&DeviceSelection {
        input: None,
        output: Some(id("spk-2")),
        camera: None,
    });
    a.start_call(1);
    wait_until("the default plays", || {
        open_output(&rig).as_deref() == Some("spk-1")
    });
    let opened = rig.lock().unwrap().opened.len();
    std::thread::park_timeout(FOLLOW_EVERY * 2 + CHECK_EVERY * 2);
    assert_eq!(rig.lock().unwrap().opened.len(), opened);
    assert_eq!(open_output(&rig).as_deref(), Some("spk-1"));
    // A new choice forgives it: chosen again, it is tried again.
    rig.lock().unwrap().refuse.clear();
    a.select(&DeviceSelection::default());
    std::thread::park_timeout(CHECK_EVERY * 2);
    a.select(&DeviceSelection {
        input: None,
        output: Some(id("spk-2")),
        camera: None,
    });
    wait_until("the chosen device", || {
        open_output(&rig).as_deref() == Some("spk-2")
    });
}

/// A stream that opens and then keeps stopping is reopened with a growing
/// delay, then given up for the default, with one report of the switch.
#[test]
fn a_stream_that_keeps_stopping_backs_off_then_falls_back_once() {
    let rig = rig();
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.select(&DeviceSelection {
        input: None,
        output: Some(id("spk-2")),
        camera: None,
    });
    a.start_call(1);
    let started = Instant::now();
    let mut stops = 0;
    while stops < MAX_BREAKS {
        wait_until("spk-2 open", || {
            open_output(&rig).as_deref() == Some("spk-2")
        });
        rig.lock()
            .unwrap()
            .output
            .as_ref()
            .unwrap()
            .health
            .report(Fault::Fatal);
        stops += 1;
        wait_until("the stream closed", || {
            open_output(&rig).as_deref() != Some("spk-2")
        });
    }
    wait_until("the default plays", || {
        open_output(&rig).as_deref() == Some("spk-1")
    });
    // Four reopen delays: 250 + 500 + 1000 + 2000 ms.
    assert!(started.elapsed() >= Duration::from_millis(3_750));
    let spk2 = |r: &Rig| r.opened.iter().filter(|(_, d)| d == "spk-2").count();
    assert_eq!(spk2(&rig.lock().unwrap()), MAX_BREAKS);
    // The switch is reported just after the default has opened (G-720).
    let mut told = None;
    wait_until("the switch is reported", || {
        told = events.try_recv().ok();
        told.is_some()
    });
    assert!(matches!(
        told,
        Some(AudioEvent::Device {
            report: DeviceReport {
                kind: DeviceKind::AudioOutput,
                status: DeviceStatus::Switched
            },
            ..
        })
    ));
    assert!(events.try_recv().is_err(), "reported once");
    std::thread::park_timeout(FOLLOW_EVERY + CHECK_EVERY);
    assert_eq!(spk2(&rig.lock().unwrap()), MAX_BREAKS, "given up");
}

/// With no output device at all the report says so, and one that is plugged
/// in is reported working once it has played for a while.
#[test]
fn a_missing_output_is_reported_and_then_working_once_plugged_in() {
    let rig = rig();
    let spare = std::mem::take(&mut rig.lock().unwrap().outputs);
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    let mut next = |what: &str| {
        let mut got = None;
        wait_until(what, || {
            if let Ok(AudioEvent::Device { report: r, .. }) = events.try_recv() {
                got = Some(r);
            }
            got.is_some()
        });
        got.unwrap()
    };
    let report = |status| DeviceReport {
        kind: DeviceKind::AudioOutput,
        status,
    };
    assert_eq!(next("missing"), report(DeviceStatus::Missing));
    rig.lock().unwrap().outputs = spare;
    assert_eq!(next("working"), report(DeviceStatus::Working));
    assert!(open_output(&rig).is_some());
}

/// An underrun is counted and the stream runs on; a lost device ends it.
#[test]
fn a_glitch_keeps_the_stream_and_a_fatal_error_reopens_it() {
    let rig = rig();
    let (_a, _frames) = start(&rig);
    let serial = |r: &SharedRig| r.lock().unwrap().output.as_ref().unwrap().serial;
    let first = serial(&rig);
    rig.lock()
        .unwrap()
        .output
        .as_ref()
        .unwrap()
        .health
        .report(Fault::Glitch);
    std::thread::park_timeout(CHECK_EVERY * 3);
    assert_eq!(serial(&rig), first, "a glitch keeps the stream");
    rig.lock()
        .unwrap()
        .output
        .as_ref()
        .unwrap()
        .health
        .report(Fault::Fatal);
    wait_until("a new stream", || {
        rig.lock()
            .unwrap()
            .output
            .as_ref()
            .is_some_and(|o| o.serial != first)
    });
}

/// A burst of changes larger than any queue ends on the last one: the
/// thread reads the wanted state on every turn.
#[test]
fn a_burst_of_selections_ends_on_the_last_one() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    for n in 0..500 {
        let out = if n % 2 == 0 { "spk-2" } else { "spk-1" };
        a.select(&DeviceSelection {
            input: None,
            output: Some(id(out)),
            camera: None,
        });
    }
    wait_until("the last choice", || {
        open_output(&rig).as_deref() == Some("spk-1")
    });
    a.select(&DeviceSelection {
        input: Some(id("mic-2")),
        output: Some(id("spk-2")),
        camera: None,
    });
    wait_until("both moved", || {
        open_output(&rig).as_deref() == Some("spk-2")
            && open_input(&rig).as_deref() == Some("mic-2")
    });
}

/// Between calls the thread sleeps until asked, and still lists devices.
#[test]
fn between_calls_a_device_list_request_is_still_answered() {
    let rig = rig();
    let a = audio(&rig);
    let _ = a.devices();
    wait_until("the first list", || a.devices().len() == 4);
    rig.lock()
        .unwrap()
        .inputs
        .push(device("mic-3", DeviceKind::AudioInput, false));
    wait_until("the new device listed", || a.devices().len() == 5);
    assert!(rig.lock().unwrap().opened.is_empty(), "nothing opened");
}

/// Opening a picker shows what is plugged in now, the first time too.
#[test]
fn a_fresh_list_has_the_device_just_plugged_in() {
    let rig = rig();
    let a = audio(&rig);
    assert_eq!(a.listed_devices().len(), 4);
    rig.lock()
        .unwrap()
        .inputs
        .push(device("mic-3", DeviceKind::AudioInput, false));
    assert_eq!(a.listed_devices().len(), 5);
}

/// The device thread is gone: the engine is told once per call, and the
/// next call starts a new one.
#[test]
fn a_device_thread_that_stopped_is_reported_and_started_again_with_the_next_call() {
    let rig = rig();
    rig.lock().unwrap().panic_on_list = true;
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    for call in 1..=2 {
        a.start_call(call);
        for kind in [DeviceKind::AudioOutput, DeviceKind::AudioInput] {
            let mut got = None;
            wait_until("the report", || {
                let _ = a.devices();
                got = events.try_recv().ok();
                got.is_some()
            });
            let status = DeviceStatus::Failed;
            let report = DeviceReport { kind, status };
            assert_eq!(got, Some(AudioEvent::Device { call, report }));
        }
        let _ = a.devices();
        assert!(events.try_recv().is_err(), "reported once");
    }
    rig.lock().unwrap().panic_on_list = false;
    a.start_call(3);
    wait_until("playout", || open_output(&rig).is_some());
}

/// The sound server restarts while both devices were given up on: nothing
/// waits out a delay, both streams open on the new connection, and no
/// switch is reported.
#[test]
fn a_sound_server_restart_opens_both_streams_again_at_once() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let mut events = a.take_events().unwrap();
    {
        let mut r = rig.lock().unwrap();
        for d in ["mic-1", "mic-2", "spk-1", "spk-2"] {
            r.refuse.insert(id(d));
        }
        r.input.as_ref().unwrap().health.report(Fault::Fatal);
        r.output.as_ref().unwrap().health.report(Fault::Fatal);
    }
    wait_until("both given up", || {
        let r = rig.lock().unwrap();
        r.input.is_none() && r.output.is_none() && r.tried.len() >= 6
    });
    let back = Instant::now();
    {
        let mut r = rig.lock().unwrap();
        r.refuse.clear();
        r.renewed = true;
    }
    let _ = a.devices();
    wait_until("both open", || {
        open_input(&rig).as_deref() == Some("mic-1")
            && open_output(&rig).as_deref() == Some("spk-1")
    });
    assert!(
        back.elapsed() < REFUSE_EXPIRY,
        "the refusals were forgotten"
    );
    while let Ok(e) = events.try_recv() {
        assert!(
            !matches!(e, AudioEvent::Device { report, .. } if report.status == DeviceStatus::Switched),
            "{e:?}"
        );
    }
}

/// A chosen device that does not open: told once that another one plays,
/// also when the default moves later.
#[test]
fn a_chosen_device_that_does_not_open_is_told_once_as_switched() {
    let rig = rig();
    rig.lock().unwrap().refuse.insert(id("spk-2"));
    let (a, _frames) = start(&rig);
    let mut events = a.take_events().unwrap();
    a.select(&DeviceSelection {
        input: None,
        output: Some(id("spk-2")),
        camera: None,
    });
    wait_until("the report", || {
        events.try_recv().is_ok_and(|e| {
            e == AudioEvent::Device {
                call: 1,
                report: DeviceReport {
                    kind: DeviceKind::AudioOutput,
                    status: DeviceStatus::Switched,
                },
            }
        })
    });
    assert_eq!(open_output(&rig).as_deref(), Some("spk-1"));
    let spk3 = device("spk-3", DeviceKind::AudioOutput, true);
    {
        let mut r = rig.lock().unwrap();
        r.outputs.iter_mut().for_each(|d| d.is_default = false);
        r.outputs.push(spk3);
    }
    wait_until("the new default", || {
        open_output(&rig).as_deref() == Some("spk-3")
    });
    assert!(events.try_recv().is_err(), "told once");
}

/// The microphone's stream broke, the user muted, and the OS default moved
/// meanwhile: the unmute opens the new default without a word, since the
/// old device is still there.
#[test]
fn a_default_that_moved_while_muted_is_not_a_switch() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let mut events = a.take_events().unwrap();
    rig.lock()
        .unwrap()
        .input
        .as_ref()
        .unwrap()
        .health
        .report(Fault::Fatal);
    wait_until("the stream closed", || open_input(&rig).is_none());
    a.set_muted(true);
    {
        let mut r = rig.lock().unwrap();
        for d in &mut r.inputs {
            d.is_default = d.id == id("mic-2");
        }
    }
    let _ = a.devices();
    std::thread::park_timeout(CHECK_EVERY * 2);
    a.set_muted(false);
    wait_until("the new default", || {
        open_input(&rig).as_deref() == Some("mic-2")
    });
    while let Ok(e) = events.try_recv() {
        assert!(!matches!(e, AudioEvent::Device { .. }), "{e:?}");
    }
}

/// A call ends and the next one starts before the device thread looks: the
/// new call is still a new one, so what was given up is tried again and
/// reports carry its name.
#[test]
fn a_call_boundary_the_device_thread_did_not_see_still_counts() {
    let rig = rig();
    for d in ["spk-1", "spk-2"] {
        rig.lock().unwrap().refuse.insert(id(d));
    }
    let a = audio(&rig);
    let mut events = a.take_events().unwrap();
    a.start_call(1);
    let mut next = || {
        let mut got = None;
        wait_until("a report", || {
            got = events.try_recv().ok();
            got.is_some()
        });
        got.unwrap()
    };
    let failed = |call| AudioEvent::Device {
        call,
        report: DeviceReport {
            kind: DeviceKind::AudioOutput,
            status: DeviceStatus::Failed,
        },
    };
    assert_eq!(next(), failed(1));
    a.end_call();
    a.start_call(2);
    assert_eq!(next(), failed(2));
}

/// Capture on a 44.1 kHz device: 10 ms there becomes whole 48 kHz frames.
#[test]
fn capture_on_a_44_1_khz_device_sends_whole_48_khz_frames() {
    let rig = rig();
    rig.lock().unwrap().input_rate = Some(44_100);
    let (_a, frames) = start(&rig);
    // One second in 10 ms device callbacks, paced so the 100 ms ring
    // never overflows.
    for n in 1..=100 {
        assert!(speak(&rig, 441, 0.25));
        if n % 5 == 0 {
            wait_until("the sender to keep up", || frames.count() + 6 >= n);
        }
    }
    wait_until("about a second of frames", || frames.count() >= 95);
    assert!(frames.count() <= 100);
    assert!(frames.0.lock().unwrap().iter().all(|f| f.len() == FRAME));
}

/// The settings' level bar: the microphone alone opens outside a call, and
/// a call's mute still closes it.
#[test]
fn a_watched_microphone_opens_outside_a_call_and_never_against_a_mute() {
    let rig = rig();
    let a = audio(&rig);
    a.watch_microphone(true);
    wait_until("the watched microphone", || open_input(&rig).is_some());
    assert!(open_output(&rig).is_none(), "nothing plays");
    // The call starts muted: no microphone, whoever watches it.
    let frames = Arc::new(Frames::default());
    a.start_call(1);
    a.set_muted(true);
    a.attach_microphone(Some(frames.clone()));
    wait_until("closed by the mute", || {
        open_input(&rig).is_none() && open_output(&rig).is_some()
    });
    a.set_muted(false);
    wait_until("open in the call", || open_input(&rig).is_some());
    assert!(speak(&rig, FRAME, 0.25));
    wait_until("a sent frame", || frames.count() == 1);
    a.set_muted(true);
    wait_until("muted", || open_input(&rig).is_none());
    // The mute ends with its call; what is heard now goes nowhere.
    a.end_call();
    wait_until("watched again", || {
        open_input(&rig).is_some() && open_output(&rig).is_none()
    });
    assert!(speak(&rig, FRAME, 0.25));
    a.watch_microphone(false);
    wait_until("closed", || open_input(&rig).is_none());
    assert_eq!(frames.count(), 1);
}

/// A call never takes over the stream the settings opened, even when the
/// device thread was too busy to see the call begin muted.
#[test]
fn a_call_opens_its_own_microphone_stream() {
    let rig = rig();
    let a = audio(&rig);
    a.watch_microphone(true);
    wait_until("the watched microphone", || open_input(&rig).is_some());
    let frames = Arc::new(Frames::default());
    {
        // The scripted host waits for this lock: the thread stays in the
        // listing until the whole call start is behind it.
        let _busy = rig.lock().unwrap();
        a.devices();
        a.start_call(1);
        a.set_muted(true);
        a.set_muted(false);
        a.attach_microphone(Some(frames.clone()));
    }
    wait_until("a second microphone stream", || {
        let inputs = |r: &Rig| {
            r.opened
                .iter()
                .filter(|(d, _)| *d == Direction::Input)
                .count()
        };
        inputs(&rig.lock().unwrap()) == 2
    });
}

/// With the real processing: its settings apply to the open microphone and
/// the output, and the level is there outside a call after a muted one.
#[test]
fn processing_settings_apply_and_the_level_survives_a_muted_call() {
    let rig = rig();
    let host = rig.clone();
    let a = SystemAudio::with_backend(
        Arc::new(move || Box::new(FakeHost(host.clone())) as Box<dyn Backend>),
        Arc::new(|p| Box::new(super::process::Processor::new(p.clone()))),
    );
    let heard = |what: &str, want: &dyn Fn(&owncord_voice_api::MicLevel) -> bool| {
        wait_until(what, || {
            speak(&rig, FRAME, 0.25);
            a.mic_level().is_some_and(|l| want(&l))
        });
    };
    a.watch_microphone(true);
    heard("an automatic threshold", &|l| l.threshold_db.is_some());
    a.set_processing(&AudioProcessing {
        sensitivity: owncord_voice_api::Sensitivity::Manual(100),
        output_volume: PeerVolume::new(50),
        ..AudioProcessing::default()
    });
    heard("no gate", &|l| l.threshold_db.is_none() && l.open);

    let half = level(5_000);
    a.start_call(1);
    a.set_muted(true);
    let mut feed = a.add_peer(None, Sound::Voice).unwrap();
    feed.push(&vec![10_000; PRIME]);
    let out = pull(a.mixer());
    assert!((out[0] - half).abs() < 1e-3, "{}", out[0]);
    wait_until("no level while muted", || a.mic_level().is_none());
    a.end_call();
    heard("a level after the muted call", &|_| true);
}

#[test]
fn the_call_end_closes_everything_and_forgets_volumes() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    a.set_volume(uid(1), Sound::Voice, PeerVolume::new(0));
    a.end_call();
    wait_until("streams closed", || {
        open_input(&rig).is_none() && open_output(&rig).is_none()
    });
    // A track of the next call plays at unity.
    let mut feed = a.add_peer(Some(uid(1)), Sound::Voice).unwrap();
    feed.push(&vec![1_000; PRIME]);
    let out = pull(a.mixer());
    assert!(out.iter().all(|s| (*s - level(1_000)).abs() < 1e-6));
}

#[test]
fn playout_renders_the_mixer_into_the_open_output() {
    let rig = rig();
    let (a, _frames) = start(&rig);
    let mut feed = a.add_peer(Some(uid(3)), Sound::Voice).unwrap();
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
