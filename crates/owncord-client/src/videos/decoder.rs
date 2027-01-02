//! The pictures of a video, one library per format (D-700). Each gives its
//! pictures as [`Planes`], at once and in the order they are decoded.

mod h264;
mod h265;

use rav1d_safe::Planes as Av1Planes;
use rusty_h264_decoder::{Decoder as H264, Decoder16 as H264Deep};
use rusty_vp9::{BitReader, Vp9Decoder, parse_uncompressed_header};

use self::h264::Lengths;
use super::picture::{Plane, Planes};
use super::{Codec, Colors, MAX_PIXELS, VideoError};

/// What the pictures are in the file, for [`Decoder::new`].
pub(super) enum Decoder {
    H264(Box<H264>, Lengths),
    H264Deep(Box<H264Deep>, Lengths),
    H265(Box<h265::Decoder>),
    Vp8(Box<vp8_decoder::Decoder>),
    /// With the colors its newest key picture gave.
    Vp9(Box<Vp9Decoder>, Option<Colors>),
    Av1(Box<rav1d_safe::Decoder>),
}

impl Decoder {
    pub(super) fn new(codec: &Codec) -> Result<Self, VideoError> {
        Ok(match codec {
            Codec::H264(setup) => return h264::open(setup),
            Codec::H265(setup) => Self::H265(Box::new(h265::Decoder::open(setup)?)),
            Codec::Vp8 => {
                let mut decoder = vp8_decoder::Decoder::new();
                decoder.set_max_pixels(MAX_PIXELS);
                Self::Vp8(Box::new(decoder))
            }
            Codec::Vp9 => Self::Vp9(Box::new(Vp9Decoder::new()), None),
            Codec::Av1 => {
                let mut settings = rav1d_safe::Settings::default();
                // More threads give the pictures later than their packets.
                settings.threads = 1;
                settings.max_frame_delay = 1;
                settings.frame_size_limit = MAX_PIXELS as u32;
                settings.strictness = rav1d_safe::Strictness::Lenient;
                let decoder = rav1d_safe::Decoder::with_settings(settings);
                Self::Av1(Box::new(decoder.map_err(|_| VideoError::Unsupported)?))
            }
        })
    }

    /// Decodes one packet and gives its picture, if it has one to show, to
    /// `take`.
    pub(super) fn decode(
        &mut self,
        data: &[u8],
        take: &mut dyn FnMut(Planes<'_>),
    ) -> Result<(), VideoError> {
        match self {
            Self::H264(decoder, lengths) => {
                let (unit, colors) = lengths.unit(data)?;
                if let Some(frame) = decoder.decode(unit).map_err(damaged)? {
                    let planes = [&frame.y, &frame.u, &frame.v];
                    let mut planes = Planes::packed(
                        (frame.width, frame.height),
                        planes.map(|p| Plane::Bytes(p)),
                    );
                    planes.colors = colors;
                    take(planes);
                    decoder.recycle_frame(frame);
                }
            }
            Self::H264Deep(decoder, lengths) => {
                let (unit, colors) = lengths.unit(data)?;
                if let Some(frame) = decoder.decode(unit).map_err(damaged)? {
                    let planes = [&frame.y, &frame.u, &frame.v];
                    let mut planes = Planes::packed(
                        (frame.width, frame.height),
                        planes.map(|p| Plane::Words(p)),
                    );
                    planes.colors = colors;
                    take(planes.deep(frame.bit_depth));
                }
            }
            Self::H265(decoder) => decoder.decode(data, take)?,
            Self::Vp8(decoder) => {
                if let Some(p) = decoder.decode(data).map_err(damaged)? {
                    let size = (p.width as usize, p.height as usize);
                    let mut planes = Planes::packed(size, [p.y, p.u, p.v].map(Plane::Bytes));
                    planes.strides = [p.y_stride, p.uv_stride, p.uv_stride];
                    // The format has one kind of colors.
                    planes.colors = Some(Colors {
                        matrix: 6,
                        transfer: 2,
                        full: false,
                    });
                    take(planes);
                }
            }
            Self::Vp9(decoder, colors) => vp9(decoder, colors, data, take)?,
            Self::Av1(decoder) => {
                let mut next = decoder.decode(data).map_err(damaged)?;
                while let Some(frame) = next {
                    av1(&frame, take);
                    next = decoder.get_frame().map_err(damaged)?;
                }
            }
        }
        Ok(())
    }
}

/// The pieces of a packet of H.264 or H.265: each has its length in front, in
/// `size` bytes. One that is cut off is the last.
fn pieces(mut data: &[u8], size: usize) -> impl Iterator<Item = Result<&[u8], VideoError>> {
    std::iter::from_fn(move || {
        let (len, rest) = data.split_at_checked(size)?;
        let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        let piece = rest.split_at_checked(len);
        data = piece.map_or(&[][..], |(_, rest)| rest);
        Some(piece.map(|(piece, _)| piece).ok_or(VideoError::Corrupt))
    })
}

fn damaged<E>(_: E) -> VideoError {
    VideoError::Corrupt
}

/// The frames of a VP9 packet: it may end with a list of their sizes (Annex B
/// of the VP9 specification).
fn vp9_frames(data: &[u8]) -> Vec<&[u8]> {
    let marker = data.last().copied().unwrap_or(0);
    let count = usize::from(marker & 7) + 1;
    let bytes = usize::from(marker >> 3 & 3) + 1;
    let index = data.len().checked_sub(2 + count * bytes);
    let sizes = index
        .filter(|_| marker >> 5 == 0b110)
        .and_then(|at| data.get(at..data.len() - 1)?.split_first())
        .filter(|(first, _)| **first == marker);
    let Some((_, sizes)) = sizes else {
        return vec![data];
    };
    let mut rest = data;
    let mut frames = Vec::new();
    for size in sizes.chunks(bytes) {
        let size = size.iter().rev().fold(0, |n, b| n << 8 | usize::from(*b));
        let Some((frame, after)) = rest.split_at_checked(size) else {
            break;
        };
        frames.push(frame);
        rest = after;
    }
    frames
}

/// Whether no frame of a VP9 packet is larger than this client decodes. The
/// decoder itself takes any size.
fn vp9_fits(data: &[u8]) -> bool {
    vp9_frames(data).into_iter().all(|frame| {
        // A frame as large as one before it reads as empty here.
        let head = parse_uncompressed_header(&mut BitReader::new(frame), &[(0, 0); 8]);
        head.is_ok_and(|h| u64::from(h.width) * u64::from(h.height) <= MAX_PIXELS)
    })
}

/// What a key picture of VP9 says about its colors (6.2 and 7.2.2 of the VP9
/// specification); `None` for another picture. The decoder reads past the
/// range.
fn vp9_colors(frame: &[u8]) -> Option<Option<Colors>> {
    let mut at = BitReader::new(frame);
    let mut bits = |len| at.f(len).ok();
    let (_, low, high) = (bits(2)?, bits(1)?, bits(1)?);
    let profile = high << 1 | low;
    if profile == 3 {
        bits(1)?;
    }
    // Not one shown again, and a key picture; then whether it is shown, how
    // mistakes are met, and its mark.
    if bits(2)? != 0 {
        return None;
    }
    bits(2 + 24)?;
    if profile >= 2 {
        bits(1)?;
    }
    let matrix = match bits(3)? {
        1 | 3 => 6,
        2 => 1,
        4 => 7,
        5 => 9,
        // Red, green and blue themselves, without a range.
        7 => return Some(None),
        _ => 2,
    };
    Some(Colors::said(matrix, 2, bits(1)? == 1))
}

fn vp9(
    decoder: &mut Vp9Decoder,
    colors: &mut Option<Colors>,
    data: &[u8],
    take: &mut dyn FnMut(Planes<'_>),
) -> Result<(), VideoError> {
    if !vp9_fits(data) {
        return Err(VideoError::Unsupported);
    }
    if let Some(said) = vp9_frames(data).into_iter().find_map(vp9_colors) {
        *colors = said;
    }
    decoder.push(data, None).map_err(damaged)?;
    loop {
        let frame = match decoder.next_frame() {
            Ok(frame) => frame,
            Err(rusty_vp9::Error::Again) => return Ok(()),
            Err(_) => return Err(VideoError::Corrupt),
        };
        let deep = frame.bit_depth > 8;
        let plane = |ix: usize| {
            let plane = frame.planes.get(ix).map_or(&[][..], Vec::as_slice);
            if deep {
                Plane::Pairs(plane)
            } else {
                Plane::Bytes(plane)
            }
        };
        let size = (frame.width as usize, frame.height as usize);
        let mut planes = Planes::packed(size, [plane(0), plane(1), plane(2)]);
        planes.half = (frame.subsampling_x > 0, frame.subsampling_y > 0);
        let stride = |ix: usize| {
            let bytes = frame.strides.get(ix).copied().unwrap_or(0);
            if deep { bytes / 2 } else { bytes }
        };
        planes.strides = [stride(0), stride(1), stride(2)];
        planes.colors = *colors;
        take(planes.deep(frame.bit_depth as u8));
    }
}

fn av1(frame: &rav1d_safe::Frame, take: &mut dyn FnMut(Planes<'_>)) {
    let size = (frame.width() as usize, frame.height() as usize);
    let raw = frame.raw_color_info();
    let half = match frame.pixel_layout() {
        rav1d_safe::PixelLayout::I444 => (false, false),
        rav1d_safe::PixelLayout::I422 => (true, false),
        _ => (true, true),
    };
    let mut give = |all: [Plane<'_>; 3], strides| {
        let mut planes = Planes::packed(size, all);
        planes.strides = strides;
        planes.half = half;
        planes.colors = Colors::said(
            raw.matrix_coefficients,
            raw.transfer_characteristics,
            raw.full_range,
        );
        take(planes.deep(frame.bit_depth()));
    };
    match frame.planes() {
        Av1Planes::Depth8(p) => {
            let (y, u, v) = (p.y(), p.u(), p.v());
            let side =
                |p: &Option<rav1d_safe::PlaneView8<'_>>| p.as_ref().map_or(0, |p| p.stride());
            let strides = [y.stride(), side(&u), side(&v)];
            let (u, v) = (u.as_ref(), v.as_ref());
            let u = u.map_or(&[][..], |p| p.as_slice());
            let v = v.map_or(&[][..], |p| p.as_slice());
            give([y.as_slice(), u, v].map(Plane::Bytes), strides);
        }
        Av1Planes::Depth16(p) => {
            let (y, u, v) = (p.y(), p.u(), p.v());
            let side =
                |p: &Option<rav1d_safe::PlaneView16<'_>>| p.as_ref().map_or(0, |p| p.stride());
            let strides = [y.stride(), side(&u), side(&v)];
            let (u, v) = (u.as_ref(), v.as_ref());
            let u = u.map_or(&[][..], |p| p.as_slice());
            let v = v.map_or(&[][..], |p| p.as_slice());
            give([y.as_slice(), u, v].map(Plane::Words), strides);
        }
    }
}

/// Whether decoding can start with a packet of a file that does not say so
/// itself.
pub(super) fn is_key(codec: &Codec, data: &[u8]) -> bool {
    match codec {
        Codec::H264(setup) => h264::is_key(setup, data),
        Codec::H265(setup) => h265::is_key(setup, data),
        Codec::Vp8 => data.first().is_some_and(|first| first & 1 == 0),
        Codec::Vp9 => vp9_frames(data).first().is_some_and(|frame| {
            let head = parse_uncompressed_header(&mut BitReader::new(frame), &[(0, 0); 8]);
            head.is_ok_and(|h| h.key_frame && !h.show_existing_frame)
        }),
        // A packet decoding can start with has a sequence header (AV1 in
        // Matroska), first or after the mark that starts a packet.
        Codec::Av1 => {
            let kind = |at: usize| data.get(at).map(|head| head >> 3 & 15);
            kind(0) == Some(1) || (kind(0) == Some(2) && kind(2) == Some(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_picture_of_vp9_says_its_colors() {
        // Profile 0: BT.709, then what no key picture has, a full range alone
        // and nothing at all.
        let said = |matrix, full| Colors::said(matrix, 2, full);
        for (frame, wanted) in [
            (
                &[0x82, 0x49, 0x83, 0x42, 0b0100_0000][..],
                Some(said(1, false)),
            ),
            (&[0x86, 0x49, 0x83, 0x42, 0b0100_0000], None),
            (&[0x82, 0x49, 0x83, 0x42, 0b0001_0000], Some(said(2, true))),
            (&[0x82, 0x49, 0x83, 0x42, 0], Some(None)),
            // Profile 2 has the depth in front of them: BT.2020.
            (&[0x92, 0x49, 0x83, 0x42, 0b0101_0000], Some(said(9, false))),
            (&[0x82, 0x49], None),
        ] {
            assert_eq!(vp9_colors(frame), wanted, "{frame:02X?}");
        }
    }
}
