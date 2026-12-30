//! Silero VAD: how likely 32 ms of sound hold a voice.
//!
//! Ported from J3vb/OwnCord `Client/public/silero-vad.js` (AGPL-3.0), whose
//! forward pass follows whisper.cpp's. The files in `models` are that
//! client's too; `models/LICENSE.txt` says where they come from.

use std::collections::HashMap;

use super::Model;

/// Samples of one scored frame, at 16 kHz.
pub(super) const SAMPLES: usize = 512;
/// Samples before the frame that count with it, and mirrored ones after it.
const CONTEXT: usize = 64;
const BINS: usize = 129;
const WINDOW: usize = 256;
/// Samples from one spectrum to the next; also the width of the memory.
const FEATURES: usize = 128;
/// Spectra of one frame.
const STEPS: usize = 4;
/// Neighbours a convolution looks at.
const KERNEL: usize = 3;
/// Channels in, channels out and stride of the convolutions.
const ENCODERS: [(usize, usize, usize); 4] =
    [(BINS, 128, 1), (128, 64, 2), (64, 64, 2), (64, FEATURES, 1)];
const TABLE: usize = WINDOW * BINS * 2;
/// Magic, the length of the name, the name, the version and the layout.
const HEADER: usize = 4 + 4 + 10 + 12 + 19 * 4;

/// The tables of a model file.
struct Weights(HashMap<String, Vec<f32>>);

/// Reads whole numbers and texts off the front of a model file.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(head)
    }

    fn int(&mut self) -> Option<usize> {
        let bytes = self.take(4)?.try_into().ok()?;
        usize::try_from(i32::from_le_bytes(bytes)).ok()
    }
}

/// A 16-bit float.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((bits >> 10) & 31);
    let mantissa = f32::from(bits & 1023);
    sign * if exponent == 0 {
        mantissa * (-24_f32).exp2()
    } else {
        (1.0 + mantissa / 1024.0) * 2_f32.powi(exponent - 15)
    }
}

impl Weights {
    fn read(file: &[u8]) -> Option<Self> {
        let mut file = Bytes(file);
        file.take(HEADER)?;
        let mut tables = HashMap::new();
        while !file.0.is_empty() {
            let (dimensions, name, kind) = (file.int()?, file.int()?, file.int()?);
            let mut len = 1;
            for _ in 0..dimensions {
                len *= file.int()?;
            }
            let name = String::from_utf8(file.take(name)?.to_vec()).ok()?;
            let values = match kind {
                0 => {
                    let (values, _) = file.take(len * 4)?.as_chunks();
                    values.iter().map(|v| f32::from_le_bytes(*v)).collect()
                }
                _ => {
                    let (values, _) = file.take(len * 2)?.as_chunks();
                    values
                        .iter()
                        .map(|v| half(u16::from_le_bytes(*v)))
                        .collect()
                }
            };
            tables.insert(name, values);
        }
        Some(Self(tables))
    }

    fn table(&mut self, name: &str, len: usize) -> Option<Vec<f32>> {
        let table = self.0.remove(&format!("_model.{name}"))?;
        (table.len() == len).then_some(table)
    }
}

/// The sum of the products, in lanes that the compiler makes one instruction.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    const LANES: usize = 8;
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<LANES>(), b.as_chunks::<LANES>());
    let mut sums = [0.0_f32; LANES];
    for (a, b) in a.iter().zip(b) {
        for ((sum, a), b) in sums.iter_mut().zip(a).zip(b) {
            *sum += a * b;
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
    sums.iter().sum::<f32>() + rest
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// One convolution with what it puts out, step after step.
struct Encoder {
    channels: usize,
    stride: usize,
    /// For each channel out, the three neighbours of each channel in.
    weights: Vec<f32>,
    bias: Vec<f32>,
    /// The neighbours of one step, in the order of `weights`.
    near: Vec<f32>,
    output: Vec<f32>,
}

impl Encoder {
    fn run(&mut self, input: &[f32]) {
        self.output.clear();
        let steps = input.len() / self.channels;
        for step in (0..steps).step_by(self.stride) {
            self.near.fill(0.0);
            for k in 0..KERNEL {
                // The step before the first and after the last are silent.
                let from = (step + k).checked_sub(1).map(|s| s * self.channels);
                let Some(from) = from.and_then(|f| input.get(f..f + self.channels)) else {
                    continue;
                };
                for (near, value) in self.near.iter_mut().skip(k).step_by(KERNEL).zip(from) {
                    *near = *value;
                }
            }
            let rows = self.weights.chunks_exact(self.near.len());
            let sums = rows
                .zip(&self.bias)
                .map(|(row, bias)| bias + dot(row, &self.near));
            self.output.extend(sums.map(|sum| sum.max(0.0)));
        }
    }
}

/// What a model remembers of the frames before.
#[derive(Clone)]
struct Memory {
    hidden: [f32; FEATURES],
    cell: [f32; FEATURES],
}

impl Memory {
    const COLD: Self = Self {
        hidden: [0.0; FEATURES],
        cell: [0.0; FEATURES],
    };
}

/// One model with its memory.
pub(super) struct Silero {
    /// The frame is scored behind the end of the one before it, as the
    /// model's own code does; else behind a mirror of its own start.
    keeps_context: bool,
    /// The cosine and the sine of each bin under the window.
    table: Vec<f32>,
    encoders: Vec<Encoder>,
    input_weights: Vec<f32>,
    state_weights: Vec<f32>,
    /// The two biases of the memory's gates, added up.
    bias: Vec<f32>,
    output_weights: Vec<f32>,
    output_bias: f32,
    padded: [f32; CONTEXT + SAMPLES + CONTEXT],
    spectra: Vec<f32>,
    memory: Memory,
    /// The memory [`Self::reset`] goes back to.
    rest: Memory,
}

impl Silero {
    /// Version 5.1.2.
    pub(super) fn first() -> Option<Self> {
        let mut weights = Weights::read(include_bytes!("../models/silero-v5.1.2.bin"))?;
        let table = weights.table("stft.forward_basis_buffer", TABLE)?;
        Self::new(weights, table, false)
    }

    /// Version 6.2.0, stored without its table, which is that of `first`. Its
    /// memory rests where seven frames of silence leave it.
    pub(super) fn second(first: &Self) -> Option<Self> {
        let weights = Weights::read(include_bytes!("../models/silero-v6.2.0-slim.bin"))?;
        let mut second = Self::new(weights, first.table.clone(), true)?;
        for _ in 0..7 {
            second.score(&[0.0; SAMPLES]);
        }
        second.rest = second.memory.clone();
        second.reset();
        Some(second)
    }

    fn new(mut weights: Weights, table: Vec<f32>, keeps_context: bool) -> Option<Self> {
        let mut encoders = Vec::new();
        for (n, (channels, out, stride)) in ENCODERS.into_iter().enumerate() {
            let name = format!("encoder.{n}.reparam_conv");
            encoders.push(Encoder {
                channels,
                stride,
                weights: weights.table(&format!("{name}.weight"), channels * out * KERNEL)?,
                bias: weights.table(&format!("{name}.bias"), out)?,
                near: vec![0.0; channels * KERNEL],
                output: Vec::with_capacity(out * STEPS),
            });
        }
        let gates = FEATURES * 4;
        let mut bias = weights.table("decoder.rnn.bias_ih", gates)?;
        let state_bias = weights.table("decoder.rnn.bias_hh", gates)?;
        for (bias, more) in bias.iter_mut().zip(state_bias) {
            *bias += more;
        }
        Some(Self {
            keeps_context,
            table,
            encoders,
            input_weights: weights.table("decoder.rnn.weight_ih", FEATURES * gates)?,
            state_weights: weights.table("decoder.rnn.weight_hh", FEATURES * gates)?,
            bias,
            output_weights: weights.table("decoder.decoder.2.weight", FEATURES)?,
            output_bias: weights
                .table("decoder.decoder.2.bias", 1)?
                .first()
                .copied()?,
            padded: [0.0; CONTEXT + SAMPLES + CONTEXT],
            spectra: Vec::with_capacity(BINS * STEPS),
            memory: Memory::COLD,
            rest: Memory::COLD,
        })
    }

    /// The spectra of `frame` with what stands around it.
    fn transform(&mut self, frame: &[f32; SAMPLES]) {
        let (before, rest) = self.padded.split_at_mut(CONTEXT);
        let (now, after) = rest.split_at_mut(SAMPLES);
        now.copy_from_slice(frame);
        if !self.keeps_context {
            mirror(before, &frame[1..=CONTEXT]);
        }
        mirror(after, &frame[SAMPLES - 1 - CONTEXT..SAMPLES - 1]);
        self.spectra.clear();
        let (bins, _) = self.table.as_chunks::<WINDOW>();
        let (cosines, sines) = bins.split_at(BINS);
        for window in self.padded.windows(WINDOW).step_by(FEATURES).take(STEPS) {
            let bins = cosines.iter().zip(sines);
            let size = bins.map(|(c, s)| dot(window, c).hypot(dot(window, s)));
            self.spectra.extend(size);
        }
        if self.keeps_context {
            self.padded.copy_within(SAMPLES..SAMPLES + CONTEXT, 0);
        }
    }
}

impl Model for Silero {
    fn reset(&mut self) {
        self.memory = self.rest.clone();
        self.padded = [0.0; CONTEXT + SAMPLES + CONTEXT];
    }

    fn score(&mut self, frame: &[f32; SAMPLES]) -> f32 {
        self.transform(frame);
        let mut input = &self.spectra;
        for encoder in &mut self.encoders {
            encoder.run(input);
            input = &encoder.output;
        }
        // The four gates of the memory: in, forget, new and out.
        let (from_input, _) = self.input_weights.as_chunks::<FEATURES>();
        let (from_state, _) = self.state_weights.as_chunks::<FEATURES>();
        let rows = from_input.iter().zip(from_state);
        let mut gates = [0.0; FEATURES * 4];
        for ((gate, bias), (from_input, from_state)) in gates.iter_mut().zip(&self.bias).zip(rows) {
            *gate = bias + dot(from_input, input) + dot(from_state, &self.memory.hidden);
        }
        let (gates, _) = gates.as_chunks::<FEATURES>();
        let [take, keep, new, out] = gates else {
            return 0.0;
        };
        let Memory { hidden, cell } = &mut self.memory;
        for (((cell, keep), take), new) in cell.iter_mut().zip(keep).zip(take).zip(new) {
            *cell = sigmoid(*keep) * *cell + sigmoid(*take) * new.tanh();
        }
        for ((hidden, cell), out) in hidden.iter_mut().zip(cell).zip(out) {
            *hidden = sigmoid(*out) * cell.tanh();
        }
        let voiced: f32 = hidden
            .iter()
            .zip(&self.output_weights)
            .map(|(hidden, weight)| hidden.max(0.0) * weight)
            .sum();
        sigmoid(self.output_bias + voiced)
    }
}

/// Fills `to` with `from` back to front.
fn mirror(to: &mut [f32], from: &[f32]) {
    for (to, from) in to.iter_mut().zip(from.iter().rev()) {
        *to = *from;
    }
}

#[cfg(test)]
mod tests {
    use owncord_testutil::recording;

    use super::*;

    /// The reference sentence 20 dB down, every third sample of it.
    fn sentence() -> Vec<[f32; SAMPLES]> {
        let speech = recording("speech");
        let (frames, _) = speech.as_chunks::<{ SAMPLES * 3 }>();
        frames
            .iter()
            .map(|f| std::array::from_fn(|i| f[i * 3] / 10.0))
            .collect()
    }

    fn starts_as(scores: &[f32], theirs: [f32; 5]) {
        for (ours, theirs) in scores.iter().zip(theirs) {
            assert!((ours - theirs).abs() < 1e-5, "{ours} for {theirs}");
        }
    }

    /// The scores of the current client's own tests (`silero-vad.test.ts`).
    #[test]
    fn both_models_score_as_in_the_current_client() {
        let mut first = Silero::first().unwrap();
        assert!(first.score(&[0.0; SAMPLES]) < 0.1);
        first.reset();
        let scores: Vec<f32> = sentence().iter().map(|f| first.score(f)).collect();
        starts_as(&scores, [0.013139, 0.656498, 0.903941, 0.950983, 0.984807]);

        let mut second = Silero::second(&first).unwrap();
        let scores: Vec<f32> = sentence().iter().map(|f| second.score(f)).collect();
        starts_as(&scores, [0.027296, 0.679495, 0.847635, 0.970695, 0.986468]);
        second.reset();
        let again: Vec<f32> = sentence().iter().map(|f| second.score(f)).collect();
        assert_eq!(again, scores, "the rest state is always the same");
    }
}
