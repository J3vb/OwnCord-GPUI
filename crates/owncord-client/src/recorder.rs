//! Recording a voice message (UI-102, D-471): the microphone the app opens
//! ([`MicInput`]) onto an Opus file, with its length and loudness. One
//! [`Recorder`] is one recording: dropping it closes the microphone and
//! forgets the sound.
//!
//! The limits and the waveform are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice-messages/{recorder,waveform}.ts`.

mod tape;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use owncord_transport::VoiceNote;

use crate::clips::{BARS, loudest};
use crate::types::UploadPolicy;
use crate::uploads::{UploadData, UploadFailure, UploadFile};
use tape::Tape;

/// A recording ends by itself here: the server takes no longer one.
pub const MAX_LENGTH: Duration = Duration::from_secs(300);

/// A shorter one is a slip.
pub const MIN_LENGTH: Duration = Duration::from_secs(1);

const FILE_NAME: &str = "voice-message.ogg";

/// Why `policy` takes no recording at all, however short.
pub fn refused_by(policy: &UploadPolicy) -> Option<UploadFailure> {
    let file = UploadFile {
        name: FILE_NAME.to_owned(),
        data: UploadData::Bytes(Arc::from([])),
    };
    file.refused_by(policy)
}

/// Takes mono 48 kHz sound as it comes in. Never on the device's own thread:
/// it may take a lock and allocate.
pub type Sound = Box<dyn FnMut(&[i16]) + Send + 'static>;

/// How far a microphone is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicState {
    /// It opens.
    Opening,
    /// It runs.
    Open,
    /// It does not (any more).
    Failed(MicFault),
}

/// Why there is no sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicFault {
    /// The system has no microphone.
    Missing,
    /// The system keeps it away from the app.
    Refused,
    /// It did not open.
    NotOpened,
    /// It stopped while it ran.
    Lost,
    /// The sound could not be stored.
    Broken,
}

/// An open microphone; dropping it closes it.
pub trait MicStream: Send {
    /// How far it is.
    fn state(&self) -> MicState;
}

/// The microphone seam: the app opens the one from the settings, tests a
/// fake.
pub trait MicInput: Send + Sync {
    /// Opens it and hands its sound to `sound`. Returns at once.
    fn open(&self, sound: Sound) -> Box<dyn MicStream>;
}

/// How far a recording is.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// The microphone opens.
    Opening,
    /// It records.
    Running {
        /// The length so far.
        length: Duration,
        /// The last levels, 0 to 1: one for each tenth of a second.
        levels: Vec<f32>,
    },
    /// It reached [`MAX_LENGTH`], and the microphone is closed.
    Full,
    /// It is lost.
    Failed(MicFault),
}

/// What the recording holds; `None` once the sound could not be stored.
type Shared = Arc<Mutex<Option<Tape>>>;

fn lock(tape: &Shared) -> MutexGuard<'_, Option<Tape>> {
    tape.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One recording.
pub struct Recorder {
    tape: Shared,
    /// `None` once it is full.
    mic: Option<Box<dyn MicStream>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder").finish_non_exhaustive()
    }
}

/// A finished recording, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    /// The file with its length and loudness.
    pub file: UploadFile,
    /// How long it plays.
    pub length: Duration,
    /// Its loudness, [`BARS`] levels from 0 to 1.
    pub bars: Vec<f32>,
}

impl Recorder {
    /// Starts one from `input`. How it went is in [`Self::progress`].
    pub fn start(input: &dyn MicInput) -> Self {
        Self::up_to(MAX_LENGTH, input)
    }

    fn up_to(most: Duration, input: &dyn MicInput) -> Self {
        let tape: Shared = Arc::new(Mutex::new(Tape::new(most).ok()));
        let to = Arc::clone(&tape);
        let mic = input.open(Box::new(move |sound| {
            let mut tape = lock(&to);
            if tape.as_mut().is_some_and(|t| t.push(sound).is_err()) {
                *tape = None;
            }
        }));
        Self {
            tape,
            mic: Some(mic),
        }
    }

    /// How far it is, with at most `levels` levels.
    pub fn progress(&mut self, levels: usize) -> Progress {
        let state = self.mic.as_ref().map(|m| m.state());
        let tape = lock(&self.tape);
        let Some(tape) = tape.as_ref() else {
            return Progress::Failed(MicFault::Broken);
        };
        if tape.full() {
            self.mic = None;
            return Progress::Full;
        }
        match state {
            Some(MicState::Failed(why)) => Progress::Failed(why),
            Some(MicState::Opening) => Progress::Opening,
            _ => Progress::Running {
                length: tape.length(),
                levels: {
                    let before = tape.levels.len().saturating_sub(levels);
                    tape.levels.iter().skip(before).copied().collect()
                },
            },
        }
    }

    /// Closes the microphone and gives the file; `None` when it is shorter
    /// than [`MIN_LENGTH`].
    ///
    /// # Errors
    ///
    /// [`MicFault::Broken`] when the sound could not be stored.
    pub fn stop(self) -> Result<Option<Recorded>, MicFault> {
        drop(self.mic);
        let tape = lock(&self.tape).take().ok_or(MicFault::Broken)?;
        let length = tape.length();
        if length < MIN_LENGTH {
            return Ok(None);
        }
        let bars = loudest(&tape.levels, BARS);
        let top = bars.iter().fold(0_f32, |top, v| top.max(*v));
        let bytes: Vec<u8> = bars
            .iter()
            .map(|v| {
                if top > 0. {
                    (v / top * 255.).round() as u8
                } else {
                    0
                }
            })
            .collect();
        let note = VoiceNote {
            duration_ms: u32::try_from(length.as_millis()).unwrap_or(u32::MAX),
            waveform: BASE64_URL_SAFE_NO_PAD.encode(&bytes),
        };
        let sound = tape.finish().map_err(|_| MicFault::Broken)?;
        Ok(Some(Recorded {
            file: UploadFile {
                name: FILE_NAME.to_owned(),
                data: UploadData::Voice(sound.into(), note),
            },
            length,
            bars: bytes.iter().map(|b| f32::from(*b) / 255.).collect(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::clips::{decode_clip, voice_clip};
    use crate::types::Attachment;

    /// A microphone whose sound and state the test sets.
    #[derive(Default)]
    struct Mic {
        sound: Mutex<Option<Sound>>,
        state: Arc<Mutex<Option<MicState>>>,
        open: Arc<AtomicBool>,
    }

    struct Stream(Arc<Mutex<Option<MicState>>>, Arc<AtomicBool>);

    impl MicStream for Stream {
        fn state(&self) -> MicState {
            self.0.lock().unwrap().unwrap_or(MicState::Open)
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            self.1.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl MicInput for Mic {
        fn open(&self, sound: Sound) -> Box<dyn MicStream> {
            *self.sound.lock().unwrap() = Some(sound);
            self.open.store(true, std::sync::atomic::Ordering::SeqCst);
            Box::new(Stream(Arc::clone(&self.state), Arc::clone(&self.open)))
        }
    }

    impl Mic {
        /// `ms` of a 440 Hz tone, in the 10 ms pieces a microphone gives.
        fn tone(&self, ms: usize, loud: f32) {
            let mut sound = self.sound.lock().unwrap();
            let sound = sound.as_mut().unwrap();
            for piece in 0..ms / 10 {
                let at = |i: usize| (piece * 480 + i) as f32 / 48_000.;
                let frame: Vec<i16> = (0..480)
                    .map(|i| ((at(i) * 440. * TAU).sin() * loud * 32_000.) as i16)
                    .collect();
                sound(&frame);
            }
        }

        fn is_open(&self) -> bool {
            self.open.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[test]
    fn a_recording_plays_back_whole_with_its_length_and_loudness() {
        let mic = Mic::default();
        let mut r = Recorder::start(&mic);
        mic.tone(800, 0.25);
        mic.tone(1_230, 1.);
        let Progress::Running { length, levels } = r.progress(3) else {
            panic!("it runs");
        };
        assert_eq!(length, Duration::from_millis(2_030));
        assert_eq!(levels.len(), 3, "the newest");
        assert!(levels.iter().all(|l| *l > 0.9), "{levels:?}");
        let done = r.stop().unwrap().unwrap();
        assert!(!mic.is_open());
        assert_eq!(done.length, length);
        assert_eq!(done.file.name, "voice-message.ogg");
        let UploadData::Voice(bytes, note) = &done.file.data else {
            panic!("a voice message");
        };
        assert!(bytes.len() < 20_000, "{} bytes", bytes.len());

        let clip = decode_clip(bytes.to_vec(), Some("ogg"), &AtomicBool::new(false)).unwrap();
        // The decoder keeps the few ms the encoder runs behind.
        let more = clip.duration().checked_sub(length).unwrap();
        assert!(more < Duration::from_millis(10), "{more:?}");

        // What the server gives everyone back.
        let sent = voice_clip(&Attachment {
            id: "a".into(),
            filename: done.file.name.clone(),
            size: 1,
            mime_type: None,
            url: None,
            width: None,
            height: None,
            duration_ms: Some(note.duration_ms),
            waveform: Some(note.waveform.clone()),
        })
        .unwrap();
        assert_eq!((sent.length, &sent.bars), (length, &done.bars));
        assert!((done.bars[0] - 0.25).abs() < 0.02, "{}", done.bars[0]);
        assert_eq!(done.bars[BARS - 1], 1., "the loudest is full");
    }

    #[test]
    fn it_ends_by_itself_and_a_slip_makes_no_message() {
        let mic = Mic::default();
        let mut r = Recorder::up_to(Duration::from_millis(1_500), &mic);
        for _ in 0..2 {
            mic.tone(1_000, 0.);
        }
        assert!(mic.is_open());
        assert_eq!(r.progress(9), Progress::Full);
        assert!(!mic.is_open(), "closed without a stop");
        let done = r.stop().unwrap().unwrap();
        assert_eq!(done.length, Duration::from_millis(1_500));
        assert_eq!(done.bars, [0.; BARS], "silence stays silence");

        let r = Recorder::start(&mic);
        mic.tone(990, 1.);
        assert_eq!(r.stop(), Ok(None));
    }

    #[test]
    fn a_microphone_that_goes_away_ends_the_recording() {
        let mic = Mic::default();
        let mut r = Recorder::start(&mic);
        let set = |s| *mic.state.lock().unwrap() = Some(s);
        set(MicState::Opening);
        assert_eq!(r.progress(9), Progress::Opening);
        set(MicState::Open);
        mic.tone(2_000, 1.);
        set(MicState::Failed(MicFault::Lost));
        assert_eq!(r.progress(9), Progress::Failed(MicFault::Lost));
        drop(r);
        assert!(!mic.is_open());
        // A frame that was still on its way.
        mic.tone(10, 1.);
    }
}
