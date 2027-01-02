//! H.264 as MP4 and Matroska have it (ISO/IEC 14496-15): each piece of a
//! picture has its length in front of it, and the parameter sets stand apart.

use std::sync::Arc;

use rusty_h264_common::bit_reader::{BitReader, OutOfData};
use rusty_h264_common::nal::{emulation_unprevent, split_annex_b};
use rusty_h264_decoder::{DecodeError, Decoder as Plain, Decoder16 as Deep};

use super::{Decoder, pieces};
use crate::videos::{Colors, MAX_PIXELS, VideoError};

const START: [u8; 4] = [0, 0, 0, 1];

/// The kinds of piece that are looked at here (ITU-T H.264, table 7-1).
const KEY: u8 = 5;
const SEQUENCE: u8 = 7;

/// The profiles whose parameter set says more about the samples (7.3.2.1.1).
const HIGH: [u32; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];

/// How the pieces of a picture are told apart.
pub(in crate::videos) struct Lengths {
    size: usize,
    /// The piece with its start codes, kept for its memory.
    unit: Vec<u8>,
    /// What the newest parameter set says about the colors.
    colors: Option<Colors>,
}

fn size(setup: &[u8]) -> Option<usize> {
    Some(usize::from(setup.get(4)? & 3) + 1)
}

/// A decoder from what an `avcC` box holds: the size of the lengths, then the
/// parameter sets.
pub(super) fn open(setup: &Arc<[u8]>) -> Result<Decoder, VideoError> {
    let size = size(setup).ok_or(VideoError::Corrupt)?;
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
        colors: sequence(&head)?.flatten(),
    };
    let mut decoder = Box::new(Plain::new());
    match decoder.decode(&head) {
        Ok(_) => Ok(Decoder::H264(decoder, lengths)),
        Err(DecodeError::Unsupported("bit depth > 8")) => {
            let mut decoder = Box::new(Deep::new());
            decoder.decode(&head).map_err(|_| VideoError::Unsupported)?;
            Ok(Decoder::H264Deep(decoder, lengths))
        }
        Err(DecodeError::Unsupported(_)) => Err(VideoError::Unsupported),
        Err(_) => Err(VideoError::Corrupt),
    }
}

impl Lengths {
    /// A packet as the decoder takes it, and which colors its picture has.
    pub(super) fn unit(&mut self, data: &[u8]) -> Result<(&[u8], Option<Colors>), VideoError> {
        self.unit.clear();
        for piece in pieces(data, self.size) {
            self.unit.extend(START);
            self.unit.extend(piece?);
        }
        if let Some(colors) = sequence(&self.unit)? {
            self.colors = colors;
        }
        Ok((&self.unit, self.colors))
    }
}

/// Whether decoding can start with a packet.
pub(super) fn is_key(setup: &[u8], data: &[u8]) -> bool {
    pieces(data, size(setup).unwrap_or(4))
        .map_while(Result::ok)
        .any(|piece| piece.first().is_some_and(|first| first & 31 == KEY))
}

/// What the sequence parameter sets in `unit` say about the colors; `None`
/// when it has none. Refuses pictures larger than this client decodes: the
/// decoder itself takes four times that. The pieces are told apart as the
/// decoder does.
fn sequence(unit: &[u8]) -> Result<Option<Option<Colors>>, VideoError> {
    let mut said = None;
    for piece in split_annex_b(unit) {
        let Some((kind, set)) = piece.split_first() else {
            continue;
        };
        if kind & 31 != SEQUENCE {
            continue;
        }
        let set = emulation_unprevent(set);
        let mut at = BitReader::new(&set);
        // One that cannot be read is refused by the decoder too.
        if pixels(&mut at).is_ok_and(|all| all > MAX_PIXELS) {
            return Err(VideoError::Unsupported);
        }
        said = Some(colors(&mut at).unwrap_or(None));
    }
    Ok(said)
}

/// How many pixels the pictures of a sequence parameter set have (7.3.2.1.1).
fn pixels(at: &mut BitReader<'_>) -> Result<u64, OutOfData> {
    let profile = at.read_bits(8)?;
    at.read_bits(16)?;
    at.read_ue()?;
    if HIGH.contains(&profile) {
        let lists = samples(at)?;
        for list in 0..lists {
            if at.read_bit()? {
                scaling(at, if list < 6 { 16 } else { 64 })?;
            }
        }
    }
    at.read_ue()?;
    match at.read_ue()? {
        0 => {
            at.read_ue()?;
        }
        1 => {
            at.read_bit()?;
            at.read_se()?;
            at.read_se()?;
            for _ in 0..at.read_ue()? {
                at.read_se()?;
            }
        }
        _ => {}
    }
    at.read_ue()?;
    at.read_bit()?;
    let (width, height) = (u64::from(at.read_ue()?) + 1, u64::from(at.read_ue()?) + 1);
    let fields = if at.read_bit()? {
        1
    } else {
        at.read_bit()?;
        2
    };
    Ok(width.saturating_mul(height).saturating_mul(fields * 256))
}

/// What a sequence parameter set says about its colors, from behind its size
/// on (7.3.2.1.1 and E.1.1).
fn colors(at: &mut BitReader<'_>) -> Result<Option<Colors>, OutOfData> {
    at.read_bit()?;
    if at.read_bit()? {
        for _ in 0..4 {
            at.read_ue()?;
        }
    }
    if !at.read_bit()? {
        return Ok(None);
    }
    // The shape of a pixel, by its number or in full.
    if at.read_bit()? && at.read_bits(8)? == 255 {
        at.read_bits(32)?;
    }
    if at.read_bit()? {
        at.read_bit()?;
    }
    if !at.read_bit()? {
        return Ok(None);
    }
    at.read_bits(3)?;
    let full = at.read_bit()?;
    let (mut transfer, mut matrix) = (2, 2);
    if at.read_bit()? {
        at.read_bits(8)?;
        transfer = at.read_bits(8)? as u8;
        matrix = at.read_bits(8)? as u8;
    }
    Ok(Colors::said(matrix, transfer, full))
}

/// Goes past what the samples are; says how many scaling lists follow.
fn samples(at: &mut BitReader<'_>) -> Result<usize, OutOfData> {
    let colors = at.read_ue()?;
    if colors == 3 {
        at.read_bit()?;
    }
    at.read_ue()?;
    at.read_ue()?;
    at.read_bit()?;
    Ok(match at.read_bit()? {
        true if colors == 3 => 12,
        true => 8,
        false => 0,
    })
}

/// Goes past a scaling list (7.3.2.1.1.1).
fn scaling(at: &mut BitReader<'_>, len: usize) -> Result<(), OutOfData> {
    let mut last = 8_i32;
    for _ in 0..len {
        last = last.wrapping_add(at.read_se()?).rem_euclid(256);
        if last == 0 {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use rusty_h264_common::bit_writer::BitWriter;

    use super::*;

    /// A sequence parameter set for pictures of this size, with `colors` as
    /// values and their lengths in bits.
    fn set(profile: u32, width: u32, height: u32, colors: &[(u32, u8)]) -> Vec<u8> {
        let mut bits = BitWriter::new();
        bits.write_bits(profile, 8);
        bits.write_bits(51, 16);
        bits.write_ue(0);
        if profile != 66 {
            let deep = if profile == 110 { 2 } else { 0 };
            for value in [1, deep, deep] {
                bits.write_ue(value);
            }
            bits.write_bit(false);
            // Scaling lists: one that ends early, one that is there whole.
            bits.write_bit(true);
            bits.write_bit(true);
            bits.write_se(-8);
            bits.write_bit(true);
            for _ in 0..16 {
                bits.write_se(1);
            }
            bits.write_bits(0, 6);
        }
        for value in [0, 0, 0, 1] {
            bits.write_ue(value);
        }
        bits.write_bit(false);
        bits.write_ue(width / 16 - 1);
        bits.write_ue(height / 16 - 1);
        for bit in [true, true, false, !colors.is_empty()] {
            bits.write_bit(bit);
        }
        for (value, len) in colors {
            bits.write_bits(*value, (*len).into());
        }
        bits.rbsp_trailing_bits();
        let mut set = vec![0x67];
        set.extend(bits.into_bytes());
        set
    }

    fn setup(set: &[u8]) -> Arc<[u8]> {
        let mut setup = vec![1, 100, 0, 51, 0xFF, 0xE1];
        setup.extend(u16::try_from(set.len()).unwrap().to_be_bytes());
        setup.extend(set);
        setup.push(0);
        setup.into()
    }

    #[test]
    fn pictures_that_are_too_large_are_not_decoded() {
        for profile in [66, 100, 110] {
            let good = setup(&set(profile, 4096, 2304, &[]));
            let Ok(Decoder::H264(_, mut lengths) | Decoder::H264Deep(_, mut lengths)) = open(&good)
            else {
                panic!("{profile}: the largest size plays");
            };
            let large = set(profile, 4096, 2320, &[]);
            let refused = open(&setup(&large)).err();
            assert_eq!(refused, Some(VideoError::Unsupported), "{profile}");
            // The size may change along the way, also inside another piece.
            for before in [&[][..], &[0x06, 5, 0, 0, 1]] {
                let piece = [before, &large].concat();
                let mut packet = u32::try_from(piece.len()).unwrap().to_be_bytes().to_vec();
                packet.extend(piece);
                let refused = lengths.unit(&packet).err();
                assert_eq!(refused, Some(VideoError::Unsupported), "{profile}");
            }
        }
    }
    #[test]
    fn pictures_say_which_colors_they_have() {
        // A pixel of 1 by 1 in full, the edges, then full range with the
        // matrix of BT.709.
        let full = [
            (1, 1),
            (255, 8),
            (1, 16),
            (1, 16),
            (0b10, 2),
            (1, 1),
            (5, 3),
            (0b11, 2),
            (1, 8),
            (1, 8),
            (1, 8),
            (0, 1),
        ];
        let wanted = Colors {
            matrix: 1,
            transfer: 1,
            full: true,
        };
        for profile in [66, 100, 110] {
            let plain = set(profile, 640, 480, &[]);
            let Ok(Decoder::H264(_, mut lengths) | Decoder::H264Deep(_, mut lengths)) =
                open(&setup(&set(profile, 640, 480, &full)))
            else {
                panic!("{profile}: opens");
            };
            assert_eq!(lengths.colors, Some(wanted), "{profile}");
            let mut packet = |piece: &[u8]| {
                let len = u32::try_from(piece.len()).unwrap().to_be_bytes();
                lengths.unit(&[&len, piece].concat()).unwrap().1
            };
            assert_eq!(packet(&[0x41, 0]), Some(wanted), "a picture keeps them");
            assert_eq!(packet(&plain), None, "a new set has its own");
        }
    }
}
