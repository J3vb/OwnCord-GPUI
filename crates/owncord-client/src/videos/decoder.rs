//! The pictures of a video, one library per format (D-700). Each gives its
//! pictures as [`Planes`], at once and in the order they are decoded.

use std::sync::Arc;

use rav1d_safe::Planes as Av1Planes;
use rusty_h264_decoder::{DecodeError, Decoder as H264, Decoder16 as H264Deep};
use rusty_vp9::{BitReader, Vp9Decoder, parse_uncompressed_header};

use super::picture::{Plane, Planes};
use super::{Codec, Colors, MAX_PIXELS, VideoError};

/// What the pictures are in the file, for [`Decoder::new`].
pub(super) enum Decoder {
    H264(Box<H264>, Lengths),
    H264Deep(Box<H264Deep>, Lengths),
    Vp8(Box<vp8_decoder::Decoder>),
    Vp9(Box<Vp9Decoder>),
    Av1(Box<rav1d_safe::Decoder>),
}

/// How the pieces of an H.264 picture are told apart in the file: each has its
/// length in front of it.
pub(super) struct Lengths {
    size: usize,
    /// The piece with its start codes, kept for its memory.
    unit: Vec<u8>,
}

const START: [u8; 4] = [0, 0, 0, 1];

impl Decoder {
    pub(super) fn new(codec: &Codec) -> Result<Self, VideoError> {
        Ok(match codec {
            Codec::H264(setup) => return h264(setup),
            Codec::Vp8 => {
                let mut decoder = vp8_decoder::Decoder::new();
                decoder.set_max_pixels(MAX_PIXELS);
                Self::Vp8(Box::new(decoder))
            }
            Codec::Vp9 => Self::Vp9(Box::new(Vp9Decoder::new())),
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
                let unit = lengths.unit(data)?;
                if let Some(frame) = decoder.decode(unit).map_err(damaged)? {
                    let planes = [&frame.y, &frame.u, &frame.v];
                    take(Planes::packed(
                        (frame.width, frame.height),
                        planes.map(|p| Plane::Bytes(p)),
                    ));
                    decoder.recycle_frame(frame);
                }
            }
            Self::H264Deep(decoder, lengths) => {
                let unit = lengths.unit(data)?;
                if let Some(frame) = decoder.decode(unit).map_err(damaged)? {
                    let planes = [&frame.y, &frame.u, &frame.v];
                    let planes = Planes::packed(
                        (frame.width, frame.height),
                        planes.map(|p| Plane::Words(p)),
                    );
                    take(planes.deep(frame.bit_depth));
                }
            }
            Self::Vp8(decoder) => {
                if let Some(p) = decoder.decode(data).map_err(damaged)? {
                    let size = (p.width as usize, p.height as usize);
                    let mut planes = Planes::packed(size, [p.y, p.u, p.v].map(Plane::Bytes));
                    planes.strides = [p.y_stride, p.uv_stride, p.uv_stride];
                    // The format has one kind of colors.
                    planes.colors = Some(Colors {
                        matrix: 6,
                        full: false,
                    });
                    take(planes);
                }
            }
            Self::Vp9(decoder) => vp9(decoder, data, take)?,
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

fn damaged<E>(_: E) -> VideoError {
    VideoError::Corrupt
}

/// A decoder from what an `avcC` box holds (ISO/IEC 14496-15): the size of the
/// lengths, then the parameter sets.
fn h264(setup: &Arc<[u8]>) -> Result<Decoder, VideoError> {
    let size = usize::from(setup.get(4).ok_or(VideoError::Corrupt)? & 3) + 1;
    let mut head = Vec::new();
    let mut rest = setup.get(5..).unwrap_or_default();
    for bits in [31, 255] {
        let Some((count, mut sets)) = rest.split_first() else {
            break;
        };
        for _ in 0..count & bits {
            let (len, after) = sets.split_first_chunk().ok_or(VideoError::Corrupt)?;
            let len = usize::from(u16::from_be_bytes(*len));
            let (set, after) = after.split_at_checked(len).ok_or(VideoError::Corrupt)?;
            head.extend(START);
            head.extend(set);
            sets = after;
        }
        rest = sets;
    }
    let lengths = Lengths {
        size,
        unit: Vec::new(),
    };
    let mut decoder = Box::new(H264::new());
    match decoder.decode(&head) {
        Ok(_) => Ok(Decoder::H264(decoder, lengths)),
        Err(DecodeError::Unsupported("bit depth > 8")) => {
            let mut decoder = Box::new(H264Deep::new());
            decoder.decode(&head).map_err(|_| VideoError::Unsupported)?;
            Ok(Decoder::H264Deep(decoder, lengths))
        }
        Err(DecodeError::Unsupported(_)) => Err(VideoError::Unsupported),
        Err(_) => Err(VideoError::Corrupt),
    }
}

impl Lengths {
    fn unit(&mut self, mut data: &[u8]) -> Result<&[u8], VideoError> {
        self.unit.clear();
        while let Some((len, rest)) = data.split_at_checked(self.size) {
            let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
            let (piece, rest) = rest.split_at_checked(len).ok_or(VideoError::Corrupt)?;
            self.unit.extend(START);
            self.unit.extend(piece);
            data = rest;
        }
        Ok(&self.unit)
    }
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

fn vp9(
    decoder: &mut Vp9Decoder,
    data: &[u8],
    take: &mut dyn FnMut(Planes<'_>),
) -> Result<(), VideoError> {
    if !vp9_fits(data) {
        return Err(VideoError::Unsupported);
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
        planes.colors = (raw.matrix_coefficients != 2 || raw.full_range).then_some(Colors {
            matrix: raw.matrix_coefficients,
            full: raw.full_range,
        });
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
        Codec::H264(setup) => {
            let size = usize::from(setup.get(4).copied().unwrap_or(3) & 3) + 1;
            let mut rest = data;
            while let Some((len, after)) = rest.split_at_checked(size) {
                let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
                if after.first().is_some_and(|first| first & 31 == 5) {
                    return true;
                }
                rest = after.get(len..).unwrap_or_default();
            }
            false
        }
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
