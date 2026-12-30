//! H.264 as MP4 and Matroska have it (ISO/IEC 14496-15): each piece of a
//! picture has its length in front of it, and the parameter sets stand apart.

use std::sync::Arc;

use rusty_h264_common::bit_reader::{BitReader, OutOfData};
use rusty_h264_common::nal::{emulation_unprevent, split_annex_b};
use rusty_h264_decoder::{DecodeError, Decoder as Plain, Decoder16 as Deep};

use super::Decoder;
use crate::videos::{MAX_PIXELS, VideoError};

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
    };
    fits(&head)?;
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
    /// A packet as the decoder takes it.
    pub(super) fn unit(&mut self, mut data: &[u8]) -> Result<&[u8], VideoError> {
        self.unit.clear();
        while let Some((len, rest)) = data.split_at_checked(self.size) {
            let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
            let (piece, rest) = rest.split_at_checked(len).ok_or(VideoError::Corrupt)?;
            self.unit.extend(START);
            self.unit.extend(piece);
            data = rest;
        }
        fits(&self.unit)?;
        Ok(&self.unit)
    }
}

/// Whether decoding can start with a packet.
pub(super) fn is_key(setup: &[u8], data: &[u8]) -> bool {
    let size = size(setup).unwrap_or(4);
    let mut rest = data;
    while let Some((len, after)) = rest.split_at_checked(size) {
        let len = len.iter().fold(0, |n, b| n << 8 | usize::from(*b));
        if after.first().is_some_and(|first| first & 31 == KEY) {
            return true;
        }
        rest = after.get(len..).unwrap_or_default();
    }
    false
}

/// Refuses pictures larger than this client decodes: the decoder itself takes
/// four times that. The pieces are told apart as the decoder does.
fn fits(unit: &[u8]) -> Result<(), VideoError> {
    for piece in split_annex_b(unit) {
        let Some((kind, set)) = piece.split_first() else {
            continue;
        };
        // One that cannot be read is refused by the decoder too.
        if kind & 31 == SEQUENCE
            && pixels(&emulation_unprevent(set)).is_ok_and(|all| all > MAX_PIXELS)
        {
            return Err(VideoError::Unsupported);
        }
    }
    Ok(())
}

/// How many pixels the pictures of a sequence parameter set have (7.3.2.1.1).
fn pixels(set: &[u8]) -> Result<u64, OutOfData> {
    let mut at = BitReader::new(set);
    let profile = at.read_bits(8)?;
    at.read_bits(16)?;
    at.read_ue()?;
    if HIGH.contains(&profile) {
        let lists = samples(&mut at)?;
        for list in 0..lists {
            if at.read_bit()? {
                scaling(&mut at, if list < 6 { 16 } else { 64 })?;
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
    let fields = if at.read_bit()? { 1 } else { 2 };
    Ok(width.saturating_mul(height).saturating_mul(fields * 256))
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

    /// A sequence parameter set for pictures of this size.
    fn sequence(profile: u32, width: u32, height: u32) -> Vec<u8> {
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
        for bit in [true, true, false, false] {
            bits.write_bit(bit);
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
            let good = setup(&sequence(profile, 4096, 2304));
            let Ok(Decoder::H264(_, mut lengths) | Decoder::H264Deep(_, mut lengths)) = open(&good)
            else {
                panic!("{profile}: the largest size plays");
            };
            let large = sequence(profile, 4096, 2320);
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
}
