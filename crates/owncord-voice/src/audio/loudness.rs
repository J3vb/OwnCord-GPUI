//! How loud playout gets: the most the volumes make of one sound together,
//! and a limiter in place of a hard cut where the mix goes over full scale.
//!
//! The limits per sound are those of J3vb/OwnCord
//! `Client/src/lib/voice/audioVolumePrefs.ts` (`MAX_GAIN`) and
//! `audioScreenshareState.ts`.

use super::frames::SAMPLE_RATE;
use super::mixer::Sound;

/// The gain of one sound: its own volume and the output volume. A voice gets
/// twice as loud at most, and a shared sound, which is made to peak near full
/// scale, never louder than it is.
pub(super) fn gain(sound: Sound, volume: f32, output: f32) -> f32 {
    let most = match sound {
        Sound::Voice => 2.0,
        Sound::Shared(_) => 1.0,
    };
    (volume * output).min(most)
}

/// The gain falls over this many frames (1 ms), so that it does not click.
const FALL: usize = SAMPLE_RATE as usize / 1000;
/// It takes half a second from nothing back to unity, so that it does not
/// follow the waves of a low tone.
const RISE: f32 = 2.0 / SAMPLE_RATE as f32;
/// The most it looks ahead (20 ms).
const AHEAD: usize = SAMPLE_RATE as usize / 50;

/// Keeps the mix within full scale. It adds no delay: at the start of each
/// device period it goes to what the loudest peak in it needs, and a peak in
/// the first millisecond gets a steeper fall.
pub(super) struct Limiter {
    /// The gain of the last frame.
    gain: f32,
}

impl Limiter {
    pub(super) fn new() -> Self {
        Self { gain: 1.0 }
    }

    /// Limits interleaved `out`, `channels` wide.
    pub(super) fn apply(&mut self, out: &mut [f32], channels: usize) {
        for part in out.chunks_mut(AHEAD * channels) {
            self.part(part, channels);
        }
    }

    fn part(&mut self, out: &mut [f32], channels: usize) {
        let start = self.gain;
        // The most gain the part as a whole takes, and how fast to fall for
        // each frame to stay within full scale on the way there.
        let mut most = 1.0_f32;
        let mut fall = 1.0 / FALL as f32;
        let mut frame = 0.0;
        for f in out.chunks_exact(channels) {
            let takes = f.iter().fold(1.0_f32, |peak, s| peak.max(s.abs())).recip();
            frame += 1.0;
            most = most.min(takes);
            fall = fall.max((start - takes) / frame);
        }
        if start >= 1.0 && most >= 1.0 {
            return;
        }
        for f in out.chunks_exact_mut(channels) {
            self.gain = if most < start {
                (self.gain - fall).max(most)
            } else {
                (self.gain + RISE).min(most)
            };
            // The clamp only takes what rounding leaves.
            f.iter_mut()
                .for_each(|s| *s = (*s * self.gain).clamp(-1.0, 1.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_proto::UserId;
    use owncord_voice_api::SharedSound;

    use super::super::frames::{FRAME, PRIME};
    use super::super::mixer::mixer;
    use super::*;

    const MUSIC: Sound = Sound::Shared(SharedSound::Music);

    /// What one of `sound` at `level` plays at, with these volumes.
    fn played(sound: Sound, volume: f32, output: f32) -> f32 {
        let (m, mut ctl, _) = mixer();
        let user = UserId::new(1).unwrap();
        ctl.set_gain(user, sound, volume);
        let mut feed = ctl.add(Some(user), sound);
        // The output volume moves while it plays.
        ctl.set_master(output);
        feed.push(&vec![8_192; PRIME * sound.channels()]);
        let mut out = vec![0.0; FRAME];
        m.render(&mut out, 1);
        out[0] / 0.25
    }

    #[test]
    fn volumes_together_make_a_voice_twice_as_loud_and_a_shared_sound_no_louder() {
        for (sound, volume, output, want) in [
            (Sound::Voice, 2.0, 2.0, 2.0),
            (Sound::Voice, 1.0, 2.0, 2.0),
            (Sound::Voice, 2.0, 0.5, 1.0),
            (Sound::Voice, 0.5, 0.5, 0.25),
            (MUSIC, 1.0, 2.0, 1.0),
            (MUSIC, 0.5, 2.0, 1.0),
            (MUSIC, 1.0, 0.5, 0.5),
        ] {
            let got = played(sound, volume, output);
            assert!(
                (got - want).abs() < 1e-6,
                "{sound:?} at {volume} and {output}: {got}"
            );
        }
    }

    /// A tone of `hz` at `level`, from sample `from` on.
    fn tone(hz: f32, level: f32, from: usize, n: usize) -> Vec<f32> {
        (from..from + n)
            .map(|i| level * (std::f32::consts::TAU * hz * i as f32 / SAMPLE_RATE as f32).sin())
            .collect()
    }

    /// The longest run of samples at one end of the scale.
    fn flat(out: &[f32]) -> usize {
        out.chunk_by(|a, b| a.to_bits() == b.to_bits())
            .filter(|run| run.first().is_some_and(|s| s.abs() > 0.99))
            .map(<[f32]>::len)
            .max()
            .unwrap_or(0)
    }

    /// Two people at full scale: no flat tops, no clicks, and at rest again
    /// after them. Edge case: the peaks fall anywhere in a period.
    #[test]
    fn a_mix_over_full_scale_is_turned_down_without_flat_tops() {
        for hz in [70.0, 440.0, 1_100.0] {
            let mut limiter = Limiter::new();
            let quiet = tone(hz, 0.5, 0, FRAME);
            let mut same = quiet.clone();
            limiter.apply(&mut same, 1);
            assert_eq!(same, quiet, "what fits is left alone");
            let mut out = Vec::new();
            for n in 0..100 {
                let mut period = tone(hz, 2.0, FRAME * n, FRAME);
                limiter.apply(&mut period, 1);
                out.extend(period);
            }
            assert!(out.iter().all(|s| s.abs() <= 1.0));
            assert!(flat(&out) <= 3, "{hz} Hz: {} at the top", flat(&out));
            // The steepest step of the tone itself, at twice full scale.
            let steepest = 2.0 * std::f32::consts::TAU * hz / SAMPLE_RATE as f32;
            let step = out
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(step < steepest + 0.05, "{hz} Hz: a step of {step}");
            // Settled: as loud as it can be.
            let loudest = out[FRAME * 90..].iter().copied().fold(0.0, f32::max);
            assert!(loudest > 0.9, "{hz} Hz: {loudest}");

            for n in 100..200 {
                limiter.apply(&mut tone(hz, 0.5, FRAME * n, FRAME), 1);
            }
            let mut period = quiet.clone();
            limiter.apply(&mut period, 1);
            assert_eq!(period, quiet);
        }
    }
}
