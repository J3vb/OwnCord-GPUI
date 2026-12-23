//! A voice message at 1.5x or 2x (D-470): the clip made shorter with the
//! voice at its own pitch, by `wsola`. It takes about a hundredth of the
//! clip's length: call it off the UI thread.

use std::num::{NonZeroU16, NonZeroU32};
use std::sync::Arc;

use wsola::{Config, TimeStretch};

use super::{Clip, MAX_CLIP_SAMPLES, Sound};

/// How fast a voice message plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speed {
    /// 1x.
    #[default]
    Normal,
    /// 1.5x.
    Faster,
    /// 2x.
    Double,
}

impl Speed {
    /// The next one round: 1x, 1.5x, 2x, 1x.
    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::Faster,
            Self::Faster => Self::Double,
            Self::Double => Self::Normal,
        }
    }

    /// Times faster than it was spoken.
    pub fn factor(self) -> f32 {
        match self {
            Self::Normal => 1.,
            Self::Faster => 1.5,
            Self::Double => 2.,
        }
    }
}

/// Half the default search: 12 ms in all still holds a whole period of a low
/// voice, for half the work.
const CONFIG: Config = Config {
    hop_ms: 15.,
    search_ms: 6.,
};

/// `sound` at `speed`, or `None` when it plays as it is: 1x, shorter than one
/// step of the work, or still too long to hold decoded. One decoded while it
/// plays (D-494) becomes one channel here.
pub fn at_speed(sound: &Sound, speed: Speed) -> Option<Sound> {
    if speed == Speed::Normal {
        return None;
    }
    let made = match sound {
        Sound::Whole(clip) => {
            let mut to = Shorter::new(clip.rate(), clip.channels(), speed)?;
            // A second at a time, so the samples are not all held twice.
            let second = clip.rate() as usize * usize::from(clip.channels());
            for part in clip.samples().chunks(second) {
                to.add(part.iter().map(|v| f32::from(*v)));
            }
            to.done()
        }
        Sound::Long(clip) => {
            let mut to = Shorter::new(clip.rate(), 1, speed)?;
            let channels = usize::from(clip.channels()).max(1);
            clip.read_all(|part| {
                let frames = part.chunks_exact(channels);
                to.add(
                    frames.map(|f| f.iter().map(|v| f32::from(*v)).sum::<f32>() / channels as f32),
                );
                to.out.len() <= MAX_CLIP_SAMPLES
            })?;
            to.done()
        }
    };
    made.map(|clip| Sound::Whole(Arc::new(clip)))
}

/// A clip on its way to a shorter one.
struct Shorter {
    work: TimeStretch,
    rate: u32,
    channels: u16,
    wide: Vec<f32>,
    part: Vec<f32>,
    out: Vec<i16>,
}

impl Shorter {
    fn new(rate: u32, channels: u16, speed: Speed) -> Option<Self> {
        let (hz, wide) = (NonZeroU32::new(rate)?, NonZeroU16::new(channels)?);
        let mut work = TimeStretch::with_config(hz, wide, CONFIG).ok()?;
        work.set_tempo(speed.factor());
        Some(Self {
            part: vec![0.; work.min_output_buff_size() * 8],
            work,
            rate,
            channels,
            wide: Vec::new(),
            out: Vec::new(),
        })
    }

    /// Takes whole frames of 16-bit samples.
    fn add(&mut self, samples: impl Iterator<Item = f32>) {
        self.wide.clear();
        self.wide.extend(samples.map(|v| v / 32_768.));
        self.work.push(&self.wide);
        self.take();
    }

    fn take(&mut self) {
        while let Ok(n @ 1..) = self.work.pull(&mut self.part) {
            let made = self.part.get(..n).unwrap_or_default();
            self.out.extend(made.iter().map(|v| (v * 32_768.) as i16));
        }
    }

    fn done(mut self) -> Option<Clip> {
        self.work.set_draining();
        self.take();
        (!self.out.is_empty()).then(|| Clip::new(self.rate, self.channels, self.out))
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// How often a tone goes up through zero, per second.
    fn pitch(clip: &Clip) -> f64 {
        let ups = clip.samples().windows(2).filter(|w| w[0] < 0 && w[1] >= 0);
        ups.count() as f64 / clip.duration().as_secs_f64()
    }

    fn whole(rate: u32, channels: u16, samples: Vec<i16>) -> Sound {
        Sound::Whole(Arc::new(Clip::new(rate, channels, samples)))
    }

    fn faster(sound: &Sound, speed: Speed) -> Option<Arc<Clip>> {
        match at_speed(sound, speed)? {
            Sound::Whole(clip) => Some(clip),
            Sound::Long(_) => panic!("a shorter clip is decoded"),
        }
    }

    fn check(sound: &Sound) {
        assert!(faster(sound, Speed::Normal).is_none());
        for (speed, seconds) in [(Speed::Faster, 2.), (Speed::Double, 1.5)] {
            let fast = faster(sound, speed).unwrap();
            let length = fast.duration().as_secs_f64();
            assert!((length - seconds).abs() < 0.06, "{speed:?}: {length}");
            assert!((pitch(&fast) - 200.).abs() < 8., "{}", pitch(&fast));
        }
    }

    fn tone(i: u32) -> i16 {
        ((f64::from(i) * 200. * TAU / 16_000.).sin() * 9_000.) as i16
    }

    #[test]
    fn a_faster_clip_is_shorter_and_keeps_its_pitch() {
        check(&whole(16_000, 1, (0..48_000).map(tone).collect()));
    }

    /// Too long to hold decoded, in stereo: it is read from its file.
    #[test]
    fn a_long_clip_plays_faster_too() {
        let mut wav = b"RIFF\x24\xee\x02\0WAVEfmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend(16_000_u32.to_le_bytes());
        wav.extend(64_000_u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0data");
        wav.extend(192_000_u32.to_le_bytes());
        for i in 0..48_000 {
            wav.extend(tone(i).to_le_bytes());
            wav.extend(tone(i).to_le_bytes());
        }
        let long = Sound::open(wav, Some("wav"), 0, &AtomicBool::new(false)).unwrap();
        assert!(matches!(long, Sound::Long(_)));
        check(&long);
    }

    #[test]
    fn a_clip_too_short_to_work_on_plays_as_it_is() {
        assert!(faster(&whole(48_000, 2, vec![5; 40]), Speed::Double).is_none());
        assert!(faster(&whole(48_000, 1, vec![]), Speed::Double).is_none());
    }
}
