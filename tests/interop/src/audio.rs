//! The synthetic audio device: capture is a known tone, playout is a
//! recorder. It sits in the engine's `AudioIo` seam (D-57), so everything
//! above the device is the real stack: the track the tone is published on,
//! the E2EE frame cryptors, the SFU, and the reader that decodes the
//! peer's track into the playout ring.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_proto::UserId;
use owncord_voice::audio::{
    AudioIo, FRAME, FrameSink, MediaEvent, PeerFeed, PeerKey, SAMPLE_RATE, Sound,
};
use owncord_voice_api::{DeviceInfo, DeviceSelection, PeerVolume, SharedSound};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};

use crate::tone::{ToneGen, ToneReport, analyze};

/// How much of each track is kept: the newest 10 s, or 5 s of stereo.
const KEEP: usize = SAMPLE_RATE as usize * 10;

/// What the tracks of one remote user delivered.
#[derive(Debug, Default)]
struct Track {
    /// The newest samples.
    recent: VecDeque<i16>,
    /// Every sample ever delivered.
    total: u64,
    /// When the last samples came.
    last: Option<Instant>,
}

/// What one remote user's audio looked like at the time of the question.
#[derive(Debug, Clone)]
pub struct Heard {
    /// The user (`None`: a track of an unknown participant).
    pub user: Option<UserId>,
    /// Samples received in total.
    pub total: u64,
    /// Time since the last samples came (`None`: none ever).
    pub idle: Option<Duration>,
    /// The measurement of the newest window.
    pub report: ToneReport,
}

/// What one shared sound of a remote user looked like at the time of the
/// question, left and right apart.
#[derive(Debug, Clone)]
pub struct HeardShared {
    /// Who shares it (`None`: an unknown participant).
    pub user: Option<UserId>,
    /// Which sound.
    pub sound: SharedSound,
    /// Time since the last samples came (`None`: none ever).
    pub idle: Option<Duration>,
    /// The strongest tone of the newest window on the left and on the
    /// right, and its share of that side's power.
    pub sides: [(f64, f64); 2],
}

/// What the engine said about remote media, per user and in total.
#[derive(Debug, Default, Clone)]
pub struct MediaNotes {
    /// Encrypted tracks played, per user.
    pub played: HashMap<Option<UserId>, u32>,
    /// Tracks left unplayed because they were not encrypted, per user.
    pub refused: HashMap<Option<UserId>, u32>,
    /// Healthy frame cryptor states seen.
    pub e2ee_ok: u64,
    /// Failed frame cryptor states: user, state name, ms since the device
    /// was made.
    pub e2ee_failures: Vec<(Option<UserId>, &'static str, u128)>,
}

#[derive(Debug, Default)]
struct Recorder {
    /// Per user (`None`: a track of an unknown participant) and sound.
    tracks: HashMap<(Option<UserId>, Sound), Track>,
}

/// The audio device of a test process.
#[derive(Debug)]
pub struct SyntheticAudio {
    handle: Handle,
    tone_hz: f64,
    recorder: Arc<Mutex<Recorder>>,
    notes: Mutex<MediaNotes>,
    born: std::time::Instant,
    muted: Arc<AtomicBool>,
    /// Frames the track source took.
    sent: Arc<AtomicU64>,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    next_key: PeerKey,
    capture: Option<JoinHandle<()>>,
    readers: HashMap<PeerKey, JoinHandle<()>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Critical sections only touch plain data.
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SyntheticAudio {
    /// A device whose microphone plays `tone_hz` (whole Hz), with tasks on
    /// `handle`'s runtime.
    pub fn new(handle: Handle, tone_hz: u32) -> Arc<Self> {
        Arc::new(Self {
            handle,
            tone_hz: f64::from(tone_hz),
            recorder: Arc::default(),
            notes: Mutex::default(),
            born: std::time::Instant::now(),
            muted: Arc::default(),
            sent: Arc::default(),
            state: Mutex::default(),
        })
    }

    /// Frames of 10 ms the published track has taken so far.
    pub fn frames_sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// What the engine said about remote media so far.
    pub fn notes(&self) -> MediaNotes {
        lock(&self.notes).clone()
    }

    /// Milliseconds since this device was made (the clock of
    /// [`MediaNotes::e2ee_failures`]).
    pub fn now_ms(&self) -> u128 {
        self.born.elapsed().as_millis()
    }

    /// The newest `samples` of every track `pick` takes, with their number
    /// and the time since the last. Copied, so that a sink never waits for a
    /// measurement: one that does loses samples (G-655).
    fn newest<K>(
        &self,
        samples: usize,
        pick: impl Fn(Option<UserId>, Sound) -> Option<K>,
    ) -> Vec<(K, u64, Option<Duration>, Vec<i16>)> {
        let rec = lock(&self.recorder);
        rec.tracks
            .iter()
            .filter_map(|((user, sound), heard)| {
                let key = pick(*user, *sound)?;
                let skip = heard.recent.len().saturating_sub(samples);
                let window = heard.recent.iter().skip(skip).copied().collect();
                let idle = heard.last.map(|at| at.elapsed());
                Some((key, heard.total, idle, window))
            })
            .collect()
    }

    /// Per user: samples of their voice received in total and the
    /// measurement of the last `window_ms` against `expected_hz`.
    pub fn heard(&self, window_ms: u32, expected_hz: f64) -> Vec<Heard> {
        let want = (SAMPLE_RATE as usize * window_ms as usize) / 1000;
        let voices = self.newest(want, |user, sound| (sound == Sound::Voice).then_some(user));
        let mut out: Vec<_> = voices
            .into_iter()
            .map(|(user, total, idle, window)| Heard {
                user,
                total,
                idle,
                report: analyze(&window, expected_hz),
            })
            .collect();
        out.sort_by_key(|h| h.user.map(UserId::get));
        out
    }

    /// Every shared sound that played, measured over the last `window_ms`.
    pub fn heard_shared(&self, window_ms: u32) -> Vec<HeardShared> {
        let want = (SAMPLE_RATE as usize * window_ms as usize) / 1000;
        let shared = self.newest(want * 2, |user, sound| match sound {
            Sound::Shared(sound) => Some((user, sound)),
            Sound::Voice => None,
        });
        let mut out: Vec<_> = shared
            .into_iter()
            .map(|((user, sound), _, idle, window)| {
                let (pairs, _) = window.as_chunks::<2>();
                let side = |at: usize| {
                    let side: Vec<i16> = pairs.iter().map(|pair| pair[at]).collect();
                    let hz = analyze(&side, 0.0).dominant_hz;
                    (hz, analyze(&side, hz).expected_share)
                };
                HeardShared {
                    user,
                    sound,
                    idle,
                    sides: [side(0), side(1)],
                }
            })
            .collect();
        out.sort_by_key(|h| (h.user.map(UserId::get), h.sound));
        out
    }
}

/// Takes the frames off the sink's side of the world: one 10 ms frame per
/// tick, the way a capture device would deliver them.
async fn capture_loop(
    sink: Arc<dyn FrameSink>,
    mut tone: ToneGen,
    muted: Arc<AtomicBool>,
    sent: Arc<AtomicU64>,
) {
    let mut tick = tokio::time::interval_at(
        Instant::now() + Duration::from_millis(10),
        Duration::from_millis(10),
    );
    tick.set_missed_tick_behavior(MissedTickBehavior::Burst);
    loop {
        tick.tick().await;
        if muted.load(Ordering::Relaxed) {
            continue;
        }
        sink.capture(&tone.next_frame());
        sent.fetch_add(1, Ordering::Relaxed);
    }
}

impl AudioIo for SyntheticAudio {
    fn devices(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }

    fn select(&self, _devices: &DeviceSelection) {}

    fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    fn set_deafened(&self, _deafened: bool) {}

    fn set_volume(&self, _user: UserId, _sound: Sound, _volume: PeerVolume) {}

    fn captures(&self) -> bool {
        true
    }

    fn start_call(&self, _call: u64) {}

    fn end_call(&self) {
        let mut st = lock(&self.state);
        if let Some(capture) = st.capture.take() {
            capture.abort();
        }
        for (_, reader) in st.readers.drain() {
            reader.abort();
        }
    }

    fn attach_microphone(&self, sink: Option<Arc<dyn FrameSink>>) {
        let mut st = lock(&self.state);
        if let Some(old) = st.capture.take() {
            old.abort();
        }
        if let Some(sink) = sink {
            st.capture = Some(self.handle.spawn(capture_loop(
                sink,
                ToneGen::new(self.tone_hz),
                Arc::clone(&self.muted),
                Arc::clone(&self.sent),
            )));
        }
    }

    fn add_peer(&self, user: Option<UserId>, sound: Sound) -> Option<PeerFeed> {
        let mut st = lock(&self.state);
        st.next_key += 1;
        let key = st.next_key;
        let (feed, mut tap) = PeerFeed::tap(key, sound);
        let recorder = Arc::clone(&self.recorder);
        let reader = self.handle.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut buf = Vec::with_capacity(FRAME * 8);
            loop {
                tick.tick().await;
                buf.clear();
                if tap.drain(&mut buf) == 0 {
                    continue;
                }
                let mut rec = lock(&recorder);
                let heard = rec.tracks.entry((user, sound)).or_default();
                heard.total += buf.len() as u64;
                heard.last = Some(Instant::now());
                heard.recent.extend(buf.iter().copied());
                let extra = heard.recent.len().saturating_sub(KEEP);
                heard.recent.drain(..extra);
            }
        });
        st.readers.insert(key, reader);
        Some(feed)
    }

    fn media_event(&self, event: MediaEvent) {
        let mut notes = lock(&self.notes);
        match event {
            MediaEvent::TrackPlayed { user, .. } => *notes.played.entry(user).or_default() += 1,
            MediaEvent::TrackRefused { user } => *notes.refused.entry(user).or_default() += 1,
            MediaEvent::E2eeState { ok: true, .. } => notes.e2ee_ok += 1,
            MediaEvent::E2eeState { user, state, .. } => {
                let at = self.born.elapsed().as_millis();
                notes.e2ee_failures.push((user, state, at));
            }
            _ => {}
        }
    }

    fn remove_peer(&self, key: PeerKey) {
        let reader = lock(&self.state).readers.remove(&key);
        if let Some(reader) = reader {
            reader.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tone::StereoTone;

    struct Count(AtomicU64, Mutex<Vec<i16>>);

    impl FrameSink for Count {
        fn capture(&self, frame: &[i16; FRAME]) {
            self.0.fetch_add(1, Ordering::Relaxed);
            lock(&self.1).extend_from_slice(frame);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn capture_sends_the_tone_in_ten_ms_frames_until_muted() {
        let audio = SyntheticAudio::new(Handle::current(), 440);
        let sink = Arc::new(Count(AtomicU64::new(0), Mutex::default()));
        audio.attach_microphone(Some(sink.clone()));
        tokio::time::sleep(Duration::from_millis(1005)).await;
        assert!((99..=101).contains(&sink.0.load(Ordering::Relaxed)));
        let r = analyze(&lock(&sink.1)[..SAMPLE_RATE as usize], 440.0);
        assert!(r.expected_share > 0.95, "{r:?}");
        audio.set_muted(true);
        let before = sink.0.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(sink.0.load(Ordering::Relaxed), before);
        audio.set_muted(false);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(sink.0.load(Ordering::Relaxed) > before);
        audio.attach_microphone(None);
        let stopped = sink.0.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(sink.0.load(Ordering::Relaxed), stopped);
    }

    #[tokio::test(start_paused = true)]
    async fn playout_records_what_the_engine_decoded_per_user() {
        let audio = SyntheticAudio::new(Handle::current(), 440);
        let u = UserId::new(7);
        let mut feed = audio.add_peer(u, Sound::Voice).unwrap();
        let mut tone = ToneGen::new(660.0);
        for _ in 0..150 {
            assert_eq!(feed.push(&tone.next_frame()), 0);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let heard = audio.heard(1000, 660.0);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].user, u);
        assert_eq!(heard[0].total, 150 * FRAME as u64);
        assert!(heard[0].idle.unwrap() <= Duration::from_millis(20));
        assert!(
            heard[0].report.expected_share > 0.95,
            "{:?}",
            heard[0].report
        );
        // The track ends: what it delivered stays for the report.
        audio.remove_peer(feed.key());
        assert_eq!(audio.heard(1000, 660.0).len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_shared_sound_is_measured_left_and_right() {
        let audio = SyntheticAudio::new(Handle::current(), 440);
        let (u, sound) = (UserId::new(7), SharedSound::Music);
        let mut feed = audio.add_peer(u, Sound::Shared(sound)).unwrap();
        let mut tones = StereoTone::new(990.0, 1320.0);
        for _ in 0..150 {
            assert_eq!(feed.push(&tones.next_block()), 0);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(audio.heard(1000, 990.0).is_empty(), "it is no voice");
        let heard = audio.heard_shared(1000);
        assert_eq!((heard.len(), heard[0].user, heard[0].sound), (1, u, sound));
        let [left, right] = heard[0].sides;
        assert_eq!((left.0, right.0), (990.0, 1320.0));
        assert!(left.1 > 0.95 && right.1 > 0.95, "{:?}", heard[0].sides);
    }

    #[tokio::test]
    async fn media_events_are_counted_per_user() {
        let audio = SyntheticAudio::new(Handle::current(), 440);
        let u = UserId::new(7);
        audio.media_event(MediaEvent::TrackPlayed {
            user: u,
            sound: Sound::Voice,
        });
        audio.media_event(MediaEvent::TrackRefused { user: u });
        audio.media_event(MediaEvent::E2eeState {
            user: u,
            ok: true,
            state: "ok",
        });
        audio.media_event(MediaEvent::E2eeState {
            user: u,
            ok: false,
            state: "decryption_failed",
        });
        let n = audio.notes();
        assert_eq!((n.played[&u], n.refused[&u], n.e2ee_ok), (1, 1, 1));
        assert_eq!(n.e2ee_failures.len(), 1);
        assert_eq!(n.e2ee_failures[0].1, "decryption_failed");
    }
}
