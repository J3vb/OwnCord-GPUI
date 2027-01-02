//! What the samples of a track hold (`stsd`).

use super::boxes::{Fields, find, full};
use crate::videos::{Codec, Colors, Shape, SoundCodec, SoundFormat, VideoError};

/// The format of the pictures in `entry`, of the kind `kind`.
pub(super) fn pictures(kind: &[u8; 4], entry: &[u8]) -> Result<(Codec, Shape), VideoError> {
    let mut at = Fields(entry);
    at.skip(24);
    let width = u32::from(at.u16().unwrap_or(0));
    let height = u32::from(at.u16().unwrap_or(0));
    let parts = entry.get(78..).unwrap_or_default();
    let codec = match kind {
        b"avc1" | b"avc3" => {
            let config = find(parts, &[b"avcC"]).ok_or(VideoError::Corrupt)?;
            Codec::H264(config.into())
        }
        b"hvc1" | b"hev1" => {
            let config = find(parts, &[b"hvcC"]).ok_or(VideoError::Corrupt)?;
            Codec::H265(config.into())
        }
        b"vp08" => Codec::Vp8,
        b"vp09" => Codec::Vp9,
        b"av01" => Codec::Av1,
        _ => return Err(VideoError::Unsupported),
    };
    // Pixels that are not square: the picture is shown wider or narrower.
    let wide = find(parts, &[b"pasp"]).map(Fields).and_then(|mut at| {
        let (across, down) = (u64::from(at.u32()?), u64::from(at.u32()?));
        u32::try_from((u64::from(width) * across).checked_div(down)?).ok()
    });
    let width = wide.filter(|w| *w > 0).unwrap_or(width);
    let colors = find(parts, &[b"colr"]).and_then(colors);
    Ok((codec, Shape::new(width, height, colors)))
}

fn colors(body: &[u8]) -> Option<Colors> {
    let mut at = Fields(body);
    let kind = at.name()?;
    if !matches!(&kind, b"nclx" | b"nclc") {
        return None;
    }
    at.skip(2);
    let transfer = at.u16()?;
    let matrix = at.u16()?;
    let full = kind == *b"nclx" && at.u8()? & 0x80 != 0;
    Some(Colors {
        matrix: u8::try_from(matrix).ok()?,
        transfer: u8::try_from(transfer).ok()?,
        full,
    })
}

/// The format of the sound in `entry`, when this client reads it.
pub(super) fn sound(kind: &[u8; 4], entry: &[u8]) -> Option<SoundFormat> {
    let mut at = Fields(entry);
    at.skip(8);
    let version = at.u16()?;
    at.skip(6);
    let channels = at.u16()?;
    at.skip(6);
    let rate = at.u32()? >> 16;
    let more = match version {
        1 => 16,
        2 => 36,
        _ => 0,
    };
    at.skip(more);
    let parts = at.rest();
    let (codec, setup) = match kind {
        b"mp4a" => {
            let esds = find(parts, &[b"esds"]).or_else(|| find(parts, &[b"wave", b"esds"]))?;
            described(full(esds)?.2)?
        }
        b".mp3" => (SoundCodec::Mp3, Vec::new()),
        b"Opus" => (SoundCodec::Opus, opus(Fields(find(parts, &[b"dOps"])?))?),
        _ => return None,
    };
    Some(SoundFormat {
        codec,
        setup,
        rate,
        channels,
    })
}

/// The codec an `esds` box names, and its setup (ISO/IEC 14496-1).
fn described(at: Fields<'_>) -> Option<(SoundCodec, Vec<u8>)> {
    let mut stream = descriptor(at, 3)?;
    stream.skip(2);
    let flags = stream.u8()?;
    if flags & 0x80 != 0 {
        stream.skip(2);
    }
    if flags & 0x40 != 0 {
        let url = stream.u8()?;
        stream.skip(url.into());
    }
    if flags & 0x20 != 0 {
        stream.skip(2);
    }
    let mut config = descriptor(stream, 4)?;
    let codec = match config.u8()? {
        0x40 | 0x66..=0x68 => SoundCodec::Aac,
        0x69 | 0x6B => return Some((SoundCodec::Mp3, Vec::new())),
        _ => return None,
    };
    config.skip(12);
    Some((codec, descriptor(config, 5)?.rest().to_vec()))
}

/// The first descriptor with this tag.
fn descriptor(mut at: Fields<'_>, tag: u8) -> Option<Fields<'_>> {
    loop {
        let found = at.u8()?;
        let mut size = 0_usize;
        for _ in 0..4 {
            let part = at.u8()?;
            size = (size << 7) | usize::from(part & 0x7F);
            if part & 0x80 == 0 {
                break;
            }
        }
        if found == tag {
            let rest = at.rest();
            return Some(Fields(rest.get(..size).unwrap_or(rest)));
        }
        at.skip(size);
    }
}

/// The `OpusHead` (RFC 7845) that says what a `dOps` box does.
fn opus(mut at: Fields<'_>) -> Option<Vec<u8>> {
    at.skip(1);
    let channels = at.u8()?;
    let (skip, rate, gain) = (at.u16()?, at.u32()?, at.u16()?);
    let mut head = b"OpusHead\x01".to_vec();
    head.push(channels);
    head.extend(skip.to_le_bytes());
    head.extend(rate.to_le_bytes());
    head.extend(gain.to_le_bytes());
    head.push(at.u8()?);
    Some(head)
}
