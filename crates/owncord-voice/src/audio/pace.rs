//! Playout at the pace of the output device.
//!
//! What is received comes in by the computer's clock and is played by the
//! sound card's. The two differ by a few samples a second, which would drain
//! or fill the rings: every few minutes a hole or a jump in every voice. So
//! the mix takes a little more or less from the rings than it plays, a sample
//! at a time, each hidden by a short fade ([`rubato::Slip`], D-513).

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Adjustable, FixedAsync, Resampler, Resizable, Slip};

use super::frames::{MIX_FRAMES, PRIME, SAMPLE_RATE};

/// What a ring holds after each period stays between these; there the mix is
/// played as it is. The least is enough for 10 ms that come late.
const LEAST: f32 = PRIME as f32 / 2.0;
const MOST: f32 = PRIME as f32;
/// The time over which what a ring holds is averaged: what comes in and what
/// goes out do so in pieces.
const AVERAGE: f32 = SAMPLE_RATE as f32 * 2.0;
/// The time in which a difference is made up for, and the most that changes
/// the pace: 0.2 % is far more than two clocks differ, and is not heard as
/// another pitch.
const MAKE_UP: f64 = SAMPLE_RATE as f64 * 10.0;
const FASTEST: f64 = 0.002;

/// How much one ring holds, on average.
#[derive(Debug, Clone, Copy)]
pub(super) struct Level(f32);

impl Level {
    /// Of a ring that starts to play, or was cut back, with `left` frames.
    pub(super) fn new(left: usize) -> Self {
        Self(count(left).clamp(LEAST, MOST))
    }

    /// Takes in what is `left` after a period of `frames`.
    pub(super) fn hear(&mut self, left: usize, frames: usize) {
        self.0 += (count(left) - self.0) * (count(frames) / AVERAGE).min(1.0);
    }
}

#[expect(clippy::cast_precision_loss, reason = "at most 250 ms of frames")]
fn count(frames: usize) -> f32 {
    frames as f32
}

/// Plays the stereo mix at the device's pace. Never allocates after
/// [`Pace::new`].
pub(super) struct Pace {
    /// `None` if it does not take the size, which it does.
    slip: Option<Slip<f32>>,
    taken: Vec<f32>,
    given: Vec<f32>,
}

impl Pace {
    pub(super) fn new() -> Self {
        let slip = Slip::new(MIX_FRAMES, 2, FixedAsync::Output).ok();
        let most = slip.as_ref().map_or(MIX_FRAMES, Slip::input_frames_max);
        Self {
            taken: vec![0.0; most * 2],
            given: vec![0.0; MIX_FRAMES * 2],
            slip,
        }
    }

    /// `frames` of stereo for the device, at most [`MIX_FRAMES`]. `mix` adds
    /// what is played to the silence it gets, a few frames more or less.
    pub(super) fn render(&mut self, frames: usize, mix: impl FnOnce(&mut [f32])) -> &[f32] {
        // A period of under four frames is too short for a fade: it is played
        // as it is.
        let slip = (self.slip.as_mut())
            .and_then(|slip| slip.set_chunk_size(frames).is_ok().then_some(slip));
        let takes = slip.as_ref().map_or(frames, |s| s.input_frames_next());
        let (Some(taken), Some(given)) = (
            self.taken.get_mut(..takes * 2),
            self.given.get_mut(..frames * 2),
        ) else {
            return &[];
        };
        taken.fill(0.0);
        mix(taken);
        let paced = slip.is_some_and(|slip| {
            let from = InterleavedSlice::new(&*taken, 2, takes);
            let to = InterleavedSlice::new_mut(&mut *given, 2, frames);
            from.is_ok_and(|from| {
                to.is_ok_and(|mut to| slip.process_into_buffer(&from, &mut to, None).is_ok())
            })
        });
        if !paced {
            given.iter_mut().zip(&*taken).for_each(|(g, t)| *g = *t);
        }
        given
    }

    /// Sets the pace of the next period from what the rings that play hold. A
    /// ring about to run dry comes first: a full one is cut back in the end.
    pub(super) fn follow(&mut self, rings: impl Iterator<Item = Level>) {
        let (low, high) = rings.fold((LEAST, MOST), |(low, high), l| {
            (low.min(l.0), high.max(l.0))
        });
        let over = if low < LEAST {
            low - LEAST
        } else {
            high - MOST
        };
        let faster = (f64::from(over) / MAKE_UP).clamp(-FASTEST, FASTEST);
        if let Some(slip) = &mut self.slip {
            // Within what it can do.
            let _ = slip.set_resample_ratio(1.0 - faster, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::frames::{FRAME, PERIOD_FRAMES};
    use super::super::mixer::{Sound, mixer};
    use super::*;

    const LEVEL: f32 = 0.5;
    const HZ: f32 = 440.0;

    /// Plays a tone for `seconds` that comes in at `rate` samples for each
    /// second of the device, which asks for these `periods` in turn: the
    /// largest step between two samples, and how much waited in its ring at
    /// the end, in milliseconds.
    fn play(rate: usize, seconds: usize, periods: &[usize]) -> (f32, usize) {
        let (m, mut ctl, _) = mixer();
        let mut feed = ctl.add(None, Sound::Voice);
        let (mut sent, mut pushed) = (0, 0);
        let mut out = vec![0.0; MIX_FRAMES];
        let (mut last, mut started, mut step) = (0.0_f32, false, 0.0_f32);
        let (mut played, mut turns) = (0, periods.iter().cycle());
        while played < seconds * SAMPLE_RATE as usize {
            let out = &mut out[..*turns.next().unwrap()];
            // Edge case: each 10 ms comes up to 8 ms late.
            while {
                let late = pushed * 7 % 9 * SAMPLE_RATE as usize / 1000;
                (played.saturating_sub(late)) * rate / SAMPLE_RATE as usize >= sent + FRAME
            } {
                let frame: Vec<i16> = (sent..sent + FRAME)
                    .map(|n| {
                        let turns = (n as f64 * f64::from(HZ) / f64::from(SAMPLE_RATE)).fract();
                        let sin = (turns * std::f64::consts::TAU).sin();
                        (sin * f64::from(LEVEL) * 32_767.0) as i16
                    })
                    .collect();
                assert_eq!(feed.push(&frame), 0);
                sent += FRAME;
                pushed += 1;
            }
            m.render(out, 1);
            played += out.len();
            for s in &*out {
                if started {
                    step = step.max((s - last).abs());
                }
                started |= *s != 0.0;
                last = *s;
            }
        }
        (step, m.with(|m| m.waiting()) * 1000 / SAMPLE_RATE as usize)
    }

    /// The tone's own steepest step, with room for the fade over a sample.
    const SMOOTH: f32 = std::f32::consts::TAU * HZ / SAMPLE_RATE as f32 * LEVEL * 1.1;

    /// Three times what two clocks differ at worst, for so long that a ring
    /// would run dry or fill up.
    #[test]
    fn a_device_with_another_clock_plays_without_a_hole_or_a_jump() {
        for rate in [48_015, 47_985] {
            let (step, waiting) = play(rate, 150, &[PERIOD_FRAMES as usize]);
            assert!(step < SMOOTH, "{rate} Hz: a step of {step}");
            assert!((1..=45).contains(&waiting), "{rate} Hz: {waiting} ms");
        }
    }

    /// PipeWire asks for as little as 32 frames, and a device whose period is
    /// no whole number of frames at 48 kHz for one more now and then.
    #[test]
    fn a_device_with_short_or_uneven_periods_does_too() {
        for periods in [&[32][..], &[441, 442, 441, 1_024, 64]] {
            for rate in [48_015, 47_985] {
                let (step, waiting) = play(rate, 120, periods);
                assert!(step < SMOOTH, "{periods:?} {rate} Hz: a step of {step}");
                assert!((1..=45).contains(&waiting), "{periods:?}: {waiting} ms");
            }
        }
    }
}
