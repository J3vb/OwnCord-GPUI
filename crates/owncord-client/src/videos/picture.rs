//! From what a decoder gives to a picture that can be drawn: shrunk to about
//! the size it is shown at, its colors turned into BGRA, and turned the way
//! the camera was held.

use super::tone::Tone;
use super::{Colors, Shape, Turn, VideoError};

/// The samples of one plane.
#[derive(Debug, Clone, Copy)]
pub(super) enum Plane<'a> {
    Bytes(&'a [u8]),
    Words(&'a [u16]),
    /// Words as pairs of bytes, the low one first.
    Pairs(&'a [u8]),
}

/// A decoded picture: how light it is and its two colors, each a plane.
#[derive(Debug, Clone, Copy)]
pub(super) struct Planes<'a> {
    width: usize,
    height: usize,
    data: [Plane<'a>; 3],
    /// Samples from one row to the next.
    pub(super) strides: [usize; 3],
    /// Whether the colors have half the width and half the height.
    pub(super) half: (bool, bool),
    /// Bits a sample.
    depth: u8,
    /// What the pictures say about their colors themselves.
    pub(super) colors: Option<Colors>,
}

impl<'a> Planes<'a> {
    /// Planes of 8 bits without room between their rows, the colors at half
    /// the size.
    pub(super) fn packed((width, height): (usize, usize), data: [Plane<'a>; 3]) -> Self {
        let half = width.div_ceil(2);
        Self {
            width,
            height,
            data,
            strides: [width, half, half],
            half: (true, true),
            depth: 8,
            colors: None,
        }
    }

    pub(super) fn deep(self, depth: u8) -> Self {
        Self { depth, ..self }
    }
}

/// A picture ready to draw.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// In pixels.
    pub width: u32,
    /// In pixels.
    pub height: u32,
    /// Blue, green, red and 255 for every pixel, row by row.
    pub bgra: Vec<u8>,
}

impl Picture {
    /// The picture as the frame GPUI's `RenderImage` takes. `None` when its
    /// bytes do not match its size.
    pub fn into_frame(self) -> Option<image::Frame> {
        image::RgbaImage::from_raw(self.width, self.height, self.bgra).map(image::Frame::new)
    }
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Picture({} x {})", self.width, self.height)
    }
}

/// The largest of those squares: the sum of its samples still fits.
const MAX_STEP: usize = 512;

/// One plane read in squares of `step` samples, each as their mean.
struct Shrunk<'a> {
    plane: Plane<'a>,
    stride: usize,
    /// The size of the plane.
    width: usize,
    height: usize,
    step: (usize, usize),
    /// What to divide a sum by, and by how much to shift it, to get 8 bits.
    shift: u8,
}

impl Shrunk<'_> {
    /// Writes row `y` of the shrunk plane to `out`.
    fn row(&self, y: usize, sums: &mut Vec<u32>, out: &mut [u8]) {
        let (across, down) = self.step;
        sums.clear();
        sums.resize(out.len(), 0);
        let mut rows = 0;
        for line in (y * down..(y + 1) * down).take_while(|line| *line < self.height) {
            let from = line * self.stride;
            let to = from + self.width;
            let read = match self.plane {
                Plane::Bytes(all) => add(sums, across, all.get(from..to), |s| u32::from(*s)),
                Plane::Words(all) => add(sums, across, all.get(from..to), |s| u32::from(*s)),
                Plane::Pairs(all) => {
                    let pairs = all.get(from * 2..to * 2).map(|row| row.as_chunks::<2>().0);
                    add(sums, across, pairs, |s| u16::from_le_bytes(*s).into())
                }
            };
            rows += u32::from(read);
        }
        let shift = u32::from(self.shift);
        let whole = across as u32 * rows.max(1);
        if whole == 1 {
            for (out, sum) in out.iter_mut().zip(sums.iter()) {
                *out = (sum >> shift).min(255) as u8;
            }
        } else {
            for (out, sum) in out.iter_mut().zip(sums.iter()) {
                *out = (((sum + whole / 2) / whole) >> shift).min(255) as u8;
            }
        }
    }
}

/// Adds a row of samples to `sums`, `across` to each. The last one may have
/// fewer: it takes the last sample more often.
fn add<S>(sums: &mut [u32], across: usize, row: Option<&[S]>, value: impl Fn(&S) -> u32) -> bool {
    let Some(row) = row else {
        return false;
    };
    if across == 1 {
        for (sum, sample) in sums.iter_mut().zip(row) {
            *sum += value(sample);
        }
        return true;
    }
    for (sum, samples) in sums.iter_mut().zip(row.chunks(across)) {
        *sum += samples.iter().map(&value).sum::<u32>();
        let missing = (across - samples.len()) as u32;
        *sum += samples.last().map_or(0, &value) * missing;
    }
    true
}

/// How colors become red, green and blue, in 1/65536.
struct Mix {
    light: i32,
    low: i32,
    red: i32,
    green: (i32, i32),
    blue: i32,
}

impl Mix {
    /// By the number the standards give a matrix (ITU-T H.273); unknown ones
    /// go by the height, as players do.
    fn of(colors: Option<Colors>, height: usize) -> Self {
        let full = colors.is_some_and(|c| c.full);
        let (r, b) = match colors.map_or(2, |c| c.matrix) {
            1 => (0.2126, 0.0722),
            4..=6 => (0.299, 0.114),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ if height >= 720 => (0.2126, 0.0722),
            _ => (0.299, 0.114),
        };
        let g = 1. - r - b;
        let (light, color) = if full {
            (1., 1.)
        } else {
            (255. / 219., 255. / 224.)
        };
        let fixed = |x: f64| (x * 65_536.).round() as i32;
        Self {
            light: fixed(light),
            low: if full { 0 } else { 16 },
            red: fixed(2. * (1. - r) * color),
            green: (
                fixed(2. * (1. - b) * b / g * color),
                fixed(2. * (1. - r) * r / g * color),
            ),
            blue: fixed(2. * (1. - b) * color),
        }
    }

    fn row(&self, [y, u, v]: [&[u8]; 3], out: &mut [u8]) {
        let pixels = out.as_chunks_mut::<4>().0.iter_mut();
        for (((out, y), u), v) in pixels.zip(y).zip(u).zip(v) {
            let light = (i32::from(*y) - self.low) * self.light + 32_768;
            let (u, v) = (i32::from(*u) - 128, i32::from(*v) - 128);
            let byte = |x: i32| (x >> 16).clamp(0, 255) as u8;
            *out = [
                byte(light + self.blue * u),
                byte(light - self.green.0 * u - self.green.1 * v),
                byte(light + self.red * v),
                255,
            ];
        }
    }
}

/// Doubles the width of a row of colors: each lies on an even pixel, one in
/// between is the mean of its neighbors.
fn widen(row: &[u8], out: &mut [u8]) {
    let next = row.iter().skip(1).chain(row.last());
    for ((out, a), b) in out.chunks_mut(2).zip(row).zip(next) {
        for (out, value) in out.iter_mut().zip([*a, a.midpoint(*b)]) {
            *out = value;
        }
    }
}

/// `planes` as a picture that covers `fit` pixels, the smallest there is
/// without making anything larger. `shape` says how it is shown.
pub(super) fn paint(
    planes: &Planes<'_>,
    shape: &Shape,
    fit: (u32, u32),
) -> Result<Picture, VideoError> {
    let (across, down) = match shape.turn {
        Turn::None | Turn::Half => fit,
        Turn::Left | Turn::Right => (fit.1, fit.0),
    };
    let times = |size: usize, fit: u32| size / (fit.max(1) as usize);
    let step = times(planes.width, across)
        .min(times(planes.height, down))
        .clamp(1, MAX_STEP);
    let (width, height) = (planes.width.div_ceil(step), planes.height.div_ceil(step));
    if width == 0 || height == 0 {
        return Err(VideoError::Corrupt);
    }
    let shift = planes.depth.saturating_sub(8);
    let plane = |ix: usize, half: (bool, bool)| {
        let side = |size: usize, half| if half { size.div_ceil(2) } else { size };
        // Halved colors are read in smaller squares, down to single samples.
        let step = |half| if half { (step / 2).max(1) } else { step };
        Some(Shrunk {
            plane: *planes.data.get(ix)?,
            stride: *planes.strides.get(ix)?,
            width: side(planes.width, half.0),
            height: side(planes.height, half.1),
            step: (step(half.0), step(half.1)),
            shift,
        })
    };
    let (Some(light), Some(u), Some(v)) = (
        plane(0, (false, false)),
        plane(1, planes.half),
        plane(2, planes.half),
    ) else {
        return Err(VideoError::Corrupt);
    };
    let colors = match (planes.colors, shape.colors) {
        (Some(own), Some(file)) => Some(own.or_from(file)),
        (own, file) => own.or(file),
    };
    let brush = Brush {
        light,
        colors: [u, v],
        gray: matches!(planes.data, [_, Plane::Bytes([]) | Plane::Words([]), _]),
        mix: Mix::of(colors, planes.height),
        tone: colors.and_then(|colors| Tone::of(colors.transfer)),
        step,
        half: planes.half,
        width,
    };
    let mut bgra = vec![0; width * height * 4];
    let bands = if width * height < LARGE {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MAX_BANDS))
    };
    let rows = height.div_ceil(bands);
    let mut parts = (0..height)
        .step_by(rows)
        .zip(bgra.chunks_mut(rows * width * 4));
    let own = parts.next();
    std::thread::scope(|scope| {
        for (from, out) in parts {
            let brush = &brush;
            scope.spawn(move || brush.rows(from, out));
        }
        if let Some((from, out)) = own {
            brush.rows(from, out);
        }
    });
    Ok(turned(bgra, (width, height), shape.turn))
}

/// From this many pixels on several threads paint a picture, each a part of
/// its rows.
const LARGE: usize = 500_000;
const MAX_BANDS: usize = 4;

/// All that is needed to paint any row of a picture.
struct Brush<'a> {
    light: Shrunk<'a>,
    colors: [Shrunk<'a>; 2],
    /// It has no colors.
    gray: bool,
    mix: Mix,
    tone: Option<&'static Tone>,
    step: usize,
    half: (bool, bool),
    /// Of a painted row, in pixels.
    width: usize,
}

impl Brush<'_> {
    /// Paints the rows from `from` on that `out` has room for.
    fn rows(&self, from: usize, out: &mut [u8]) {
        let mut row = vec![0; self.width];
        let mut colors = [vec![128; self.width], vec![128; self.width]];
        let mut sums = Vec::new();
        let mut lines = ColorRows::new(self.step, self.half, self.light.width);
        for (y, out) in (from..).zip(out.chunks_exact_mut(self.width * 4)) {
            self.light.row(y, &mut sums, &mut row);
            if !self.gray {
                let [u, v] = &self.colors;
                let [a, b] = &mut colors;
                lines.row([u, v], y, &mut sums, [a, b]);
            }
            let [a, b] = &colors;
            self.mix.row([&row, a, b], out);
            if let Some(tone) = self.tone {
                tone.row(out);
            }
        }
    }
}

/// The rows of colors that go with the rows of light.
struct ColorRows {
    /// Whether a color has to be spread over two pixels, and over two rows.
    spread: (bool, bool),
    /// For an odd step, colors are taken where the pixel is.
    step: usize,
    half: (bool, bool),
    narrow: Vec<u8>,
    below: Vec<u8>,
}

impl ColorRows {
    fn new(step: usize, half: (bool, bool), width: usize) -> Self {
        Self {
            spread: (half.0 && step == 1, half.1 && step == 1),
            step,
            half,
            narrow: vec![0; width],
            below: vec![0; width],
        }
    }

    fn row(
        &mut self,
        planes: [&Shrunk<'_>; 2],
        y: usize,
        sums: &mut Vec<u32>,
        out: [&mut Vec<u8>; 2],
    ) {
        for (plane, out) in planes.into_iter().zip(out) {
            // Halved colors in squares of an odd size do not line up with the
            // light: the square that starts nearest is taken.
            let steps = plane.step.1;
            let line = |y: usize| {
                if self.half.1 {
                    y * self.step / 2 / steps
                } else {
                    y
                }
            };
            let last = plane.height.div_ceil(steps).saturating_sub(1);
            let used = if self.half.0 {
                plane.width.div_ceil(plane.step.0)
            } else {
                out.len()
            };
            let Some(narrow) = self.narrow.get_mut(..used) else {
                continue;
            };
            plane.row(line(y).min(last), sums, narrow);
            if self.spread.1 {
                // A row of colors lies between two of light.
                let other = if y % 2 == 0 {
                    (y / 2).saturating_sub(1)
                } else {
                    (y / 2 + 1).min(last)
                };
                let Some(below) = self.below.get_mut(..used) else {
                    continue;
                };
                plane.row(other, sums, below);
                for (near, far) in narrow.iter_mut().zip(below.iter()) {
                    let both = 3 * u16::from(*near) + u16::from(*far) + 2;
                    *near = (both / 4) as u8;
                }
            }
            if self.spread.0 {
                widen(narrow, out);
            } else if self.half.0 && self.step % 2 == 1 {
                for (x, out) in out.iter_mut().enumerate() {
                    let at = x * self.step / 2 / plane.step.0;
                    *out = narrow.get(at.min(used - 1)).copied().unwrap_or(128);
                }
            } else {
                for (out, color) in out.iter_mut().zip(narrow.iter()) {
                    *out = *color;
                }
            }
        }
    }
}

fn turned(bgra: Vec<u8>, (width, height): (usize, usize), turn: Turn) -> Picture {
    let picture = |bgra, width: usize, height: usize| Picture {
        width: width as u32,
        height: height as u32,
        bgra,
    };
    let pixels = bgra.as_chunks::<4>().0;
    match turn {
        Turn::None => picture(bgra, width, height),
        Turn::Half => {
            let all = pixels.iter().rev().flatten().copied().collect();
            picture(all, width, height)
        }
        Turn::Left | Turn::Right => {
            let mut all = Vec::with_capacity(bgra.len());
            for y in 0..width {
                for x in 0..height {
                    let at = if turn == Turn::Right {
                        (height - 1 - x) * width + y
                    } else {
                        x * width + (width - 1 - y)
                    };
                    all.extend(pixels.get(at).copied().unwrap_or_default());
                }
            }
            picture(all, height, width)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    /// Edge case: the largest and lightest picture there is, shown tiny.
    #[test]
    fn the_sum_of_many_samples_fits() {
        let all = vec![(1 << 14) - 1; 2304 * 4096];
        let half = vec![1 << 13; 1152 * 2048];
        let data = [&all, &half, &half].map(|plane| Plane::Words(plane));
        let planes = Planes::packed((4096, 2304), data).deep(14);
        let picture = paint(&planes, &Shape::new(4096, 2304, None), (1, 1)).unwrap();
        assert_eq!((picture.width, picture.height), (8, 5));
        assert_eq!(picture.bgra, [255; 8 * 5 * 4]);
    }

    /// Edge case: a large picture is painted by several threads, and its last
    /// part has fewer rows. Each row is where it belongs.
    #[test]
    fn the_rows_of_a_large_picture_are_in_their_order() {
        let (width, height) = (1024_usize, 1001_usize);
        let light: Vec<u8> = (0..width * height)
            .map(|at| (at / width / 4) as u8)
            .collect();
        let half = vec![128; width / 2 * height.div_ceil(2)];
        let data = [&light, &half, &half].map(|plane| Plane::Bytes(plane));
        let mut planes = Planes::packed((width, height), data);
        planes.colors = Some(Colors {
            matrix: 1,
            transfer: 1,
            full: true,
        });
        let picture = paint(&planes, &Shape::new(1024, 1001, None), (1024, 1001)).unwrap();
        for (y, row) in picture.bgra.chunks_exact(width * 4).enumerate() {
            let gray = (y / 4) as u8;
            assert!(
                row.as_chunks::<4>()
                    .0
                    .iter()
                    .all(|p| *p == [gray, gray, gray, 255]),
                "{y}"
            );
        }
        assert_eq!(picture.bgra.len(), width * height * 4);
    }
    /// What the pictures leave unknown is taken from the file: HDR whose
    /// pictures name only their matrix looks as the file says.
    #[test]
    fn the_file_fills_in_what_the_pictures_leave_unknown() {
        const HDR10: u8 = 16;
        let light: Vec<u16> = (0..64 * 64).map(|at| (at % 64) as u16 * 13 + 64).collect();
        let half = vec![512; 32 * 32];
        let colors = |transfer| Colors {
            matrix: 9,
            transfer,
            full: false,
        };
        let painted = |said, file| {
            let data = [&light, &half, &half].map(|plane| Plane::Words(plane));
            let mut planes = Planes::packed((64, 64), data).deep(10);
            planes.colors = Some(colors(said));
            let shape = Shape::new(64, 64, Some(colors(file)));
            paint(&planes, &shape, (64, 64)).unwrap().bgra
        };
        let known = painted(HDR10, HDR10);
        assert_eq!(painted(2, HDR10), known);
        assert_ne!(painted(1, HDR10), known, "what they do say counts");
    }
}
