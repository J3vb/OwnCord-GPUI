//! Capture rate conversion: whatever rate the input device runs at, the
//! sender thread turns its mono samples into whole 10 ms 48 kHz frames.
//!
//! A device at 48 kHz passes straight to the framer. Any other rate goes
//! through rubato's synchronous FFT resampler (fixed ratio, fixed block
//! sizes), whose buffers are all allocated in [`ToFrames::new`]; converting
//! never allocates (D-57). This runs on the sender thread, never in the
//! device callback.

use rtrb::Consumer;
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use super::frames::{FRAME, Framer, SAMPLE_RATE, to_i16};

/// Device-rate mono samples in, 10 ms 48 kHz frames out.
pub(crate) struct ToFrames {
    framer: Framer,
    convert: Convert,
}

enum Convert {
    /// The device runs at 48 kHz.
    Direct,
    /// Any other rate: one resampler block at a time.
    Resample {
        fft: Box<Fft<f32>>,
        input: Vec<f32>,
        output: Vec<f32>,
    },
}

impl ToFrames {
    /// A converter from `rate` Hz. Fails on a rate the resampler does not
    /// take (zero).
    pub(crate) fn new(rate: u32) -> Result<Self, String> {
        let convert = if rate == SAMPLE_RATE {
            Convert::Direct
        } else {
            let rate = usize::try_from(rate).map_err(|e| e.to_string())?;
            // About 10 ms per block; rubato rounds it to the ratio.
            let chunk = (rate / 100).max(1);
            let fft = Fft::<f32>::new(rate, SAMPLE_RATE as usize, chunk, 1, FixedSync::Both)
                .map_err(|e| e.to_string())?;
            Convert::Resample {
                input: vec![0.0; fft.input_frames_max()],
                output: vec![0.0; fft.output_frames_max()],
                fft: Box::new(fft),
            }
        };
        Ok(Self {
            framer: Framer::default(),
            convert,
        })
    }

    /// The most device-rate samples one conversion step takes at once; the
    /// ring feeding it must hold at least this many.
    pub(crate) fn block(&self) -> usize {
        match &self.convert {
            Convert::Direct => FRAME,
            Convert::Resample { input, .. } => input.len(),
        }
    }

    /// Converts every whole block waiting in `ring`; `frame` gets each 48 kHz
    /// frame as it completes. A part block stays in the ring.
    pub(crate) fn drain(&mut self, ring: &mut Consumer<f32>, mut frame: impl FnMut(&[i16; FRAME])) {
        let Self { framer, convert } = self;
        match convert {
            Convert::Direct => {
                if let Ok(chunk) = ring.read_chunk(ring.slots()) {
                    let (a, b) = chunk.as_slices();
                    framer.push(a.iter().chain(b).map(|s| to_i16(*s)), &mut frame);
                    chunk.commit_all();
                }
            }
            Convert::Resample { fft, input, output } => loop {
                let need = fft.input_frames_next();
                let Some(block) = input.get_mut(..need) else {
                    return;
                };
                if ring.pop_entire_slice(block).is_err() {
                    return;
                }
                let written = {
                    let Ok(from) = InterleavedSlice::new(&input[..], 1, need) else {
                        return;
                    };
                    let room = output.len();
                    let Ok(mut to) = InterleavedSlice::new_mut(&mut output[..], 1, room) else {
                        return;
                    };
                    match fft.process_into_buffer(&from, &mut to, None) {
                        Ok((_, written)) => written,
                        Err(_) => return,
                    }
                };
                let out = output.get(..written).unwrap_or_default();
                framer.push(out.iter().map(|s| to_i16(*s)), &mut frame);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    /// One second of a 1 kHz tone at `rate`, fed in device-sized pieces;
    /// the 48 kHz frames that come out.
    fn convert(rate: u32) -> Vec<[i16; FRAME]> {
        let mut to = ToFrames::new(rate).unwrap();
        let (mut tx, mut rx) = RingBuffer::<f32>::new((rate as usize / 10).max(to.block() * 2));
        let mut frames = Vec::new();
        let piece = rate as usize / 200; // 5 ms device callbacks
        let tone: Vec<f32> = (0..rate as usize)
            .map(|n| {
                let t = n as f32 / rate as f32;
                0.5 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin()
            })
            .collect();
        for part in tone.chunks(piece) {
            tx.push_entire_slice(part).unwrap();
            to.drain(&mut rx, |f| frames.push(*f));
        }
        frames
    }

    /// Sign changes in a frame: a 1 kHz tone at 48 kHz has 20 per 10 ms.
    fn crossings(frame: &[i16; FRAME]) -> usize {
        frame
            .windows(2)
            .filter(|w| (w[0] < 0) != (w[1] < 0))
            .count()
    }

    fn check(rate: u32) {
        let frames = convert(rate);
        // One second in is 100 frames out, less the resampler's delay
        // (well under 50 ms).
        assert!(
            (95..=100).contains(&frames.len()),
            "{rate} Hz gave {} frames",
            frames.len()
        );
        // Past the delay, each frame carries the tone at its own pitch.
        for frame in &frames[10..frames.len() - 1] {
            let n = crossings(frame);
            assert!((19..=21).contains(&n), "{rate} Hz: {n} crossings");
        }
    }

    #[test]
    fn a_44_1_khz_device_gives_whole_48_khz_frames() {
        check(44_100);
    }

    #[test]
    fn a_16_khz_device_gives_whole_48_khz_frames() {
        check(16_000);
    }

    #[test]
    fn a_48_khz_device_passes_straight_through() {
        let frames = convert(48_000);
        assert_eq!(frames.len(), 100);
        assert!(frames.iter().all(|f| crossings(f) >= 19));
    }
}
