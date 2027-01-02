//! HDR pictures on a screen that is not (D-704): the light of BT.2100, as
//! HLG (phones) or PQ, brought down to what sRGB holds. The numbers follow
//! what Chromium shows of the same pictures.

use std::sync::LazyLock;

/// How much light stands for white in HLG at 1, and in PQ at 10,000 nits.
const HLG_PEAK: f32 = 500. / 203.;
const PQ_PEAK: f32 = 10_000. / 406.;

/// Up to here light stays as it is; above it is pressed together, so that
/// `HLG_PEAK` ends at white.
const KNEE: f32 = 0.4;

/// The steps of light the tables have, up to 1.
const STEPS: usize = 4096;

pub(super) struct Tone {
    /// The light a byte of red, green or blue stands for.
    light: [f32; 256],
    /// What light is multiplied by, by how light the pixel is.
    gain: Vec<f32>,
    /// The byte sRGB has for an amount of light.
    byte: Vec<u8>,
}

fn step(light: f32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a float becomes the nearest number there is"
    )]
    let step = (light * STEPS as f32 + 0.5) as usize;
    step.min(STEPS)
}

/// What light above white and just below it becomes.
fn press(light: f32) -> f32 {
    if light <= KNEE {
        return light;
    }
    let above = (light - KNEE) / (1. - KNEE);
    let most = (HLG_PEAK - KNEE) / (1. - KNEE);
    let pressed = above * (1. + above / (most * most)) / (1. + above);
    (KNEE + (1. - KNEE) * pressed).min(1.)
}

fn hlg(signal: f32) -> f32 {
    if signal <= 0.5 {
        signal * signal / 3.
    } else {
        (((signal - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.
    }
}

/// The part of `PQ_PEAK` a signal stands for.
fn pq(signal: f32) -> f32 {
    let root = signal.powf(1. / 78.843_75);
    let above = (root - 0.835_937_5).max(0.);
    (above / (18.851_563 - 18.687_5 * root)).powf(1. / 0.159_301_76)
}

fn srgb(light: f32) -> f32 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1. / 2.4) - 0.055
    }
}

impl Tone {
    /// For the transfer with this number in ITU-T H.273, when it is an HDR
    /// one.
    pub(super) fn of(transfer: u8) -> Option<&'static Self> {
        static HLG: LazyLock<Tone> = LazyLock::new(|| Tone::new(true));
        static PQ: LazyLock<Tone> = LazyLock::new(|| Tone::new(false));
        match transfer {
            18 => Some(&HLG),
            16 => Some(&PQ),
            _ => None,
        }
    }

    fn new(is_hlg: bool) -> Self {
        let part = |ix: usize| ix as f32 / STEPS as f32;
        let mut light = [0.; 256];
        for (ix, light) in light.iter_mut().enumerate() {
            let signal = ix as f32 / 255.;
            // PQ is held to `HLG_PEAK` too, and both fit the tables.
            *light = if is_hlg {
                hlg(signal)
            } else {
                (pq(signal) * PQ_PEAK / HLG_PEAK).min(1.)
            };
        }
        // HLG says how light the scene was; a screen makes that steeper.
        let steeper = |ix| if is_hlg { part(ix).powf(0.2) } else { 1. };
        Self {
            light,
            gain: (0..=STEPS).map(|ix| HLG_PEAK * steeper(ix)).collect(),
            byte: (0..=STEPS)
                .map(|ix| (srgb(part(ix)) * 255.).round() as u8)
                .collect(),
        }
    }

    /// Turns a row of BGRA from HDR into sRGB.
    pub(super) fn row(&self, bgra: &mut [u8]) {
        for pixel in bgra.as_chunks_mut::<4>().0 {
            let [b, g, r, _] = pixel.map(|byte| self.light.get(usize::from(byte)).copied());
            let (r, g, b) = (r.unwrap_or(0.), g.unwrap_or(0.), b.unwrap_or(0.));
            let all = 0.2627 * r + 0.678 * g + 0.0593 * b;
            let gain = self.gain.get(step(all)).copied().unwrap_or(0.);
            let most = r.max(g).max(b) * gain;
            // All three by as much, so that a color stays what it is.
            let gain = if most > KNEE {
                gain * press(most) / most
            } else {
                gain
            };
            let (r, g, b) = (r * gain, g * gain, b * gain);
            // From the primaries of BT.2020 to those of sRGB.
            let byte = |light: f32| self.byte.get(step(light)).copied().unwrap_or(255);
            *pixel = [
                byte(-0.0182 * r - 0.1006 * g + 1.1187 * b),
                byte(-0.1246 * r + 1.1329 * g - 0.0083 * b),
                byte(1.6605 * r - 0.5876 * g - 0.0728 * b),
                255,
            ];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Chromium's canvas gives for pixels of these signals.
    #[test]
    fn hdr_looks_as_in_the_current_client() {
        let hlg = [
            ([0, 0, 0], [0, 0, 0]),
            ([51, 51, 51], [31, 31, 31]),
            ([102, 102, 102], [76, 76, 76]),
            ([153, 153, 153], [126, 126, 126]),
            ([204, 204, 204], [206, 206, 206]),
            ([255, 255, 255], [254, 254, 254]),
            ([128, 0, 0], [110, 0, 0]),
            ([0, 128, 0], [0, 102, 0]),
            ([0, 0, 128], [0, 0, 73]),
            ([191, 115, 77], [204, 76, 57]),
        ];
        let pq = [
            ([51, 51, 51], [18, 18, 18]),
            ([119, 119, 119], [112, 112, 112]),
            ([153, 153, 153], [200, 200, 200]),
            ([187, 187, 187], [249, 249, 249]),
            ([255, 255, 255], [255, 255, 255]),
            ([128, 0, 0], [164, 0, 0]),
        ];
        for (transfer, pixels) in [(18, &hlg[..]), (16, &pq[..])] {
            let tone = Tone::of(transfer).unwrap();
            for ([r, g, b], wanted) in pixels {
                let mut pixel = [*b, *g, *r, 255];
                tone.row(&mut pixel);
                let got = [pixel[2], pixel[1], pixel[0]];
                let close = got.iter().zip(wanted).all(|(a, b)| a.abs_diff(*b) <= 8);
                assert!(close, "{transfer}: {got:?} instead of {wanted:?}");
            }
        }
        assert!(Tone::of(1).is_none(), "BT.709 is no HDR");
    }
}
