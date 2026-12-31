//! H.265 (HEVC) as MP4 and Matroska have it (ISO/IEC 14496-15), which is how
//! phones record: pieces with their length in front, as in H.264.

use rusty_h265::bits::BitReader;
use rusty_h265::nal::{NalHeader, NalType, unescape};
use rusty_h265::ps::{Pps, Sps, parse_pps, parse_sps};
use rusty_h265::slice::parse_slice_header;
use rusty_h265::{Error, Picture};

use super::pieces;
use crate::videos::picture::{Plane, Planes};
use crate::videos::{Colors, MAX_PIXELS, VideoError};

/// The most pixels of the pictures that are kept for others to refer to: as
/// many as the levels of the standard allow at our largest size, and more.
const MAX_KEPT: u64 = 8 * MAX_PIXELS;

/// A piece that says it starts a picture, and nothing else. The decoder ends
/// the picture before it, and then finds that this one cannot be read.
const NEXT: [u8; 3] = [2, 1, 0x80];

/// The decoder, and what is checked before it reserves memory.
pub(in crate::videos) struct Decoder {
    inner: rusty_h265::Decoder,
    /// How many bytes a length has.
    size: usize,
    sequences: Vec<Sps>,
    pictures: Vec<Pps>,
    /// What the parameter set of the last picture says about its colors.
    colors: Option<Colors>,
}

fn size(setup: &[u8]) -> Option<usize> {
    Some(usize::from(setup.get(21)? & 3) + 1)
}

fn failed(error: Error) -> VideoError {
    match error {
        Error::Unsupported(_) => VideoError::Unsupported,
        _ => VideoError::Corrupt,
    }
}

impl Decoder {
    /// From what an `hvcC` box holds: the size of the lengths, then the
    /// parameter sets by their kind.
    pub(super) fn open(setup: &[u8]) -> Result<Self, VideoError> {
        let mut inner = rusty_h265::Decoder::new();
        inner.max_luma_samples = MAX_PIXELS;
        let mut decoder = Self {
            inner,
            size: size(setup).ok_or(VideoError::Corrupt)?,
            sequences: Vec::new(),
            pictures: Vec::new(),
            colors: None,
        };
        let mut rest = setup.get(23..).unwrap_or_default();
        for _ in 0..setup.get(22).copied().unwrap_or(0) {
            let Some(([_, count @ ..], sets)) = rest.split_first_chunk::<3>() else {
                break;
            };
            rest = sets;
            for _ in 0..u16::from_be_bytes(*count) {
                let (len, after) = rest.split_first_chunk().ok_or(VideoError::Corrupt)?;
                let len = usize::from(u16::from_be_bytes(*len));
                let (set, after) = after.split_at_checked(len).ok_or(VideoError::Corrupt)?;
                decoder.push(set)?;
                rest = after;
            }
        }
        Ok(decoder)
    }

    /// Decodes a packet and gives its picture to `take`, at once: the decoder
    /// by itself holds pictures back until it knows their order.
    pub(super) fn decode(
        &mut self,
        data: &[u8],
        take: &mut dyn FnMut(Planes<'_>),
    ) -> Result<(), VideoError> {
        let before = self.inner.stats.pictures;
        let mut done = Ok(());
        for piece in pieces(data, self.size) {
            done = done.and(piece.and_then(|piece| self.push(piece)));
        }
        let _ended = self.inner.push_nal(&NEXT, None);
        // Those it held back were given before.
        while self.inner.next_frame().is_ok() {}
        done?;
        if self.inner.stats.pictures > before
            && let Some(last) = self.inner.dpb().last().filter(|last| last.output_flag)
        {
            show(&last.pic, self.colors, take);
        }
        Ok(())
    }

    fn push(&mut self, piece: &[u8]) -> Result<(), VideoError> {
        let head = NalHeader::parse(piece).ok_or(VideoError::Corrupt)?;
        // Another layer, such as the other eye of a spatial video.
        if head.layer_id != 0 {
            return Ok(());
        }
        let body = piece.get(2..).unwrap_or_default();
        match head.nal_type {
            NalType::Sps => {
                let set = parse_sps(&unescape(body).data).map_err(failed)?;
                fits(&set, buffers(&set))?;
                self.sequences.retain(|other| other.id != set.id);
                self.sequences.push(set);
            }
            NalType::Pps => {
                let set = parse_pps(&unescape(body).data).map_err(failed)?;
                self.pictures.retain(|other| other.id != set.id);
                self.pictures.push(set);
            }
            // The first piece of a picture says which others it refers to;
            // the decoder makes up those that are not there.
            kind if kind.is_vcl() && body.first().is_some_and(|first| first & 0x80 != 0) => {
                self.refers(&head, body)?;
            }
            _ => {}
        }
        self.inner.push_nal(piece, None).map_err(failed)
    }

    fn refers(&mut self, head: &NalHeader, body: &[u8]) -> Result<(), VideoError> {
        let body = unescape(body);
        let sets = |id| {
            let picture = self.pictures.iter().find(|set| set.id == id)?;
            let sequence = (self.sequences.iter()).find(|set| set.id == picture.sps_id)?;
            Some((sequence, picture))
        };
        let mut at = BitReader::new(&body.data);
        let slice = parse_slice_header(&mut at, head, &sets, None).map_err(failed)?;
        let (sequence, _) = sets(slice.pps_id).ok_or(VideoError::Corrupt)?;
        let others = slice.st_rps.neg.len() + slice.st_rps.pos.len() + slice.long_term.len();
        fits(sequence, others as u64)?;
        self.colors = colors(sequence);
        Ok(())
    }
}

fn colors(set: &Sps) -> Option<Colors> {
    let vui = set.vui.as_ref()?;
    let known = |number: u8| if number == 0 { 2 } else { number };
    let (matrix, transfer) = (
        known(vui.matrix_coeffs),
        known(vui.transfer_characteristics),
    );
    (matrix != 2 || vui.video_full_range_flag).then_some(Colors {
        matrix,
        transfer,
        full: vui.video_full_range_flag,
    })
}

fn buffers(set: &Sps) -> u64 {
    let layer = set.ordering.get(usize::from(set.max_sub_layers_minus1));
    layer.map_or(0, |layer| layer.max_dec_pic_buffering_minus1.into())
}

/// Refuses pictures larger than this client decodes, more of them at once
/// than there is room for, and color samples of another depth.
fn fits(set: &Sps, others: u64) -> Result<(), VideoError> {
    let pixels = u64::from(set.width) * u64::from(set.height);
    if pixels > MAX_PIXELS
        || pixels.saturating_mul(others) > MAX_KEPT
        || set.chroma_format_idc != 0 && set.bit_depth_luma != set.bit_depth_chroma
    {
        return Err(VideoError::Unsupported);
    }
    Ok(())
}

fn show(picture: &Picture, colors: Option<Colors>, take: &mut dyn FnMut(Planes<'_>)) {
    let (left, top, width, height) = picture.crop;
    // The colors at half the width, and at half the height.
    let half = (
        matches!(picture.chroma_format_idc, 1 | 2),
        picture.chroma_format_idc == 1,
    );
    let [y, u, v] = &picture.planes;
    let (across, down) = (left >> u8::from(half.0), top >> u8::from(half.1));
    let planes = [(y, left, top), (u, across, down), (v, across, down)];
    let mut planes = Planes::packed(
        (width, height),
        planes.map(|(plane, left, top)| {
            let from = top * plane.stride + left;
            Plane::Words(plane.data.get(from..).unwrap_or_default())
        }),
    );
    planes.strides = [y.stride, u.stride, v.stride];
    planes.half = half;
    planes.colors = colors;
    take(planes.deep(picture.bit_depth_luma));
}

/// Whether decoding can start with a packet.
pub(super) fn is_key(setup: &[u8], data: &[u8]) -> bool {
    pieces(data, size(setup).unwrap_or(4))
        .map_while(Result::ok)
        .any(|piece| NalHeader::parse(piece).is_some_and(|head| head.nal_type.is_irap()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use rusty_h264_common::bit_writer::BitWriter;

    use super::*;

    fn piece(kind: u8, bits: BitWriter) -> Vec<u8> {
        let mut piece = vec![kind << 1, 1];
        piece.extend(bits.into_bytes());
        piece
    }

    /// A sequence parameter set for pictures of this size, that keeps so many
    /// of them.
    fn sequence(width: u32, height: u32, kept: u32) -> Vec<u8> {
        colored(0, (width, height), kept, None)
    }

    /// One with this id, and with this transfer in the colors of BT.2020.
    fn colored(id: u32, (width, height): (u32, u32), kept: u32, transfer: Option<u32>) -> Vec<u8> {
        let mut bits = BitWriter::new();
        // The Main profile, at level 5.1.
        bits.write_bits(1, 8);
        bits.write_bits(1, 8);
        for part in [0x6000, 0, 0xB000, 0, 0] {
            bits.write_bits(part, 16);
        }
        bits.write_bits(153, 8);
        for value in [id, 1, width, height] {
            bits.write_ue(value);
        }
        bits.write_bit(false);
        for value in [0, 0, 4] {
            bits.write_ue(value);
        }
        bits.write_bit(true);
        for value in [kept, 0, 0, 0, 3, 0, 3, 0, 0] {
            bits.write_ue(value);
        }
        bits.write_bits(0, 4);
        bits.write_ue(0);
        bits.write_bits(0, 3);
        bits.write_bit(transfer.is_some());
        if let Some(transfer) = transfer {
            // Only what the signal is: its format, its range, its colors.
            for (value, len) in [(0b001, 3), (5, 3), (0b01, 2), (9, 8), (transfer, 8), (9, 8)] {
                bits.write_bits(value, len);
            }
            bits.write_bits(0, 7);
        }
        bits.write_bit(false);
        bits.rbsp_trailing_bits();
        piece(33, bits)
    }

    fn picture() -> Vec<u8> {
        let mut bits = BitWriter::new();
        bits.write_ue(0);
        bits.write_ue(0);
        bits.write_bits(0, 7);
        for value in [0, 0, 0] {
            bits.write_ue(value);
        }
        bits.write_bits(0, 3);
        bits.write_ue(0);
        bits.write_ue(0);
        bits.write_bits(0, 10);
        bits.write_ue(0);
        bits.write_bits(0, 2);
        bits.rbsp_trailing_bits();
        piece(34, bits)
    }

    /// The start of a picture that refers to so many others.
    fn slice(others: u32) -> Vec<u8> {
        let mut bits = BitWriter::new();
        bits.write_bit(true);
        bits.write_ue(0);
        bits.write_ue(1);
        bits.write_bits(9, 8);
        bits.write_bit(false);
        bits.write_ue(others);
        bits.write_ue(0);
        for _ in 0..others {
            bits.write_ue(0);
            bits.write_bit(true);
        }
        bits.write_bit(false);
        bits.write_ue(0);
        bits.write_ue(0);
        bits.rbsp_trailing_bits();
        piece(1, bits)
    }

    fn setup(sets: &[Vec<u8>]) -> Vec<u8> {
        let mut setup = vec![1; 21];
        setup.extend([3, u8::try_from(sets.len()).unwrap()]);
        for set in sets {
            setup.extend([set[0] >> 1, 0, 1]);
            setup.extend(u16::try_from(set.len()).unwrap().to_be_bytes());
            setup.extend(set);
        }
        setup
    }

    #[test]
    fn pictures_that_are_too_large_are_not_decoded() {
        let good = setup(&[sequence(4096, 2304, 6), picture()]);
        let mut decoder = Decoder::open(&good).unwrap();
        assert_eq!(decoder.sequences[0].output_size(), (4096, 2304));
        for (width, height, kept) in [(4096, 2312, 6), (4096, 2304, 9)] {
            let large = sequence(width, height, kept);
            let refused = Decoder::open(&setup(std::slice::from_ref(&large))).err();
            assert_eq!(refused, Some(VideoError::Unsupported), "{height}, {kept}");
            // The size may change along the way.
            assert_eq!(decoder.push(&large), Err(VideoError::Unsupported));
        }
    }

    /// Edge case: a picture that refers to more others than there is room for.
    #[test]
    fn a_picture_refers_to_as_many_as_there_is_room_for() {
        for (width, height, most) in [(4096, 2304, 8), (1920, 1080, 16)] {
            let sets = setup(&[sequence(width, height, 6), picture()]);
            let mut decoder = Decoder::open(&sets).unwrap();
            assert_eq!(decoder.push(&slice(most)), Ok(()), "{width}");
            let more = decoder.push(&slice(most + 1));
            assert!(more.is_err(), "{width}");
        }
    }

    /// Edge case: a file has parameter sets that its pictures do not use.
    #[test]
    fn the_colors_are_those_of_the_set_a_picture_uses() {
        let size = (1920, 1080);
        let sets = [
            colored(0, size, 6, Some(18)),
            colored(1, size, 6, Some(1)),
            picture(),
        ];
        let mut decoder = Decoder::open(&setup(&sets)).unwrap();
        assert_eq!(decoder.push(&slice(1)), Ok(()));
        let used = decoder
            .colors
            .map(|colors| (colors.matrix, colors.transfer));
        assert_eq!(used, Some((9, 18)));
    }
}
