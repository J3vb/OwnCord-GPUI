//! How much memory the tables of a Vorbis file take, added up from its setup
//! header before symphonia builds them: symphonia bounds every codebook, but
//! not all of them together (up to 256). The header is read the same way
//! symphonia-codec-vorbis does (section 3.2.1 of the Vorbis I specification).

use symphonia::core::io::{BitReaderRtl, ReadBitsRtl};

/// The most the tables may take, in bytes. By this count those of libvorbis
/// take at most 20 MB (six channels, best quality).
const MAX_TABLES: u64 = 64 * 1024 * 1024;

/// What one entry of a codebook takes in the table its codes are looked up
/// in, at most: codes are read 8 bits at a time, and what is left of a long
/// one takes 256 places of 8 bytes that it may share with one other.
const ENTRY_BYTES: u64 = 1024;

/// The size of the identification header, which comes before the setup one.
const IDENTIFICATION: usize = 30;

/// Whether a decoder can be made from `headers`, the extra data of a Vorbis
/// track, as every container gives it: the identification and the setup
/// header, one after the other.
pub(super) fn tables_fit(headers: &[u8]) -> bool {
    (headers.starts_with(b"\x01vorbis"))
        .then(|| headers.get(IDENTIFICATION..)?.strip_prefix(b"\x05vorbis"))
        .flatten()
        .and_then(tables)
        .is_some()
}

/// The size of the tables of the codebooks in `setup`; `None` when that is
/// over the limit, or the codebooks cannot be read.
fn tables(setup: &[u8]) -> Option<u64> {
    let mut bits = Bits(BitReaderRtl::new(setup));
    let mut total = 0;
    for _ in 0..=bits.read(8)? {
        codebook(&mut bits, &mut total)?;
    }
    Some(total)
}

/// Reads past a codebook, after adding what it takes to `total`.
fn codebook(bits: &mut Bits<'_>, total: &mut u64) -> Option<()> {
    if bits.read(24)? != 0x56_4342 {
        return None;
    }
    let (dimensions, entries) = (bits.read(16)?, bits.read(24)?);
    let mut add = |bytes: u64| {
        *total += u64::from(entries) * bytes;
        (*total <= MAX_TABLES).then_some(())
    };
    add(ENTRY_BYTES)?;
    if bits.flag()? {
        // Runs of entries, each one bit longer than the last.
        bits.read(5)?;
        let mut left = entries;
        while left > 0 {
            left = left.checked_sub(bits.read(u32::BITS - left.leading_zeros())?)?;
        }
    } else if bits.flag()? {
        for _ in 0..entries {
            if bits.flag()? {
                bits.read(5)?;
            }
        }
    } else {
        for _ in 0..entries {
            bits.read(5)?;
        }
    }
    let values = match bits.read(4)? {
        0 => return Some(()),
        1 => lookup_values(entries, dimensions)?,
        2 => entries.checked_mul(dimensions)?,
        _ => return None,
    };
    // A vector of floats for every entry.
    add(4 * u64::from(dimensions))?;
    bits.read(32)?;
    bits.read(32)?;
    let size = bits.read(4)? + 1;
    bits.flag()?;
    for _ in 0..values {
        bits.read(size)?;
    }
    Some(())
}

/// How many values the vectors of a codebook are made of (section 9.2.3), by
/// symphonia's own arithmetic, so that both read on at the same bit.
fn lookup_values(entries: u32, dimensions: u32) -> Option<u32> {
    let dimensions = u16::try_from(dimensions).ok().filter(|d| *d > 0)?;
    Some((entries as f32).powf(1. / f32::from(dimensions)).floor() as u32)
}

struct Bits<'a>(BitReaderRtl<'a>);

impl Bits<'_> {
    /// The next `count` bits, at most 32.
    fn read(&mut self, count: u32) -> Option<u32> {
        self.0.read_bits_leq32(count).ok()
    }

    fn flag(&mut self) -> Option<bool> {
        self.0.read_bool().ok()
    }
}
