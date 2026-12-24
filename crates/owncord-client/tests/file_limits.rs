//! What a file may state about itself (D-156, IMG-3): how long a clip is, and
//! how large the tables of its codec are.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use owncord_client::clips::{ClipError, MAX_CLIP_SAMPLES, Sound};
use owncord_client::images::{DecodeFailure, decode};

fn open(bytes: Vec<u8>, ext: &str, most: usize) -> Result<Sound, ClipError> {
    Sound::open(bytes, Some(ext), most, &AtomicBool::new(false))
}

/// An EBML element of a WebM.
fn element(id: &[u8], data: &[u8]) -> Vec<u8> {
    let size = (data.len() as u64 | 1 << 56).to_be_bytes();
    [id, &size, data].concat()
}

/// A WebM with `packets` of sound at `rate`, which say how many seconds they
/// last.
fn webm(codec: &str, private: &[u8], rate: f64, packets: &[(&[u8], u64)]) -> Vec<u8> {
    let track = [
        element(&[0xD7], &[1]),       // number
        element(&[0x73, 0xC5], &[1]), // UID
        element(&[0x83], &[2]),       // audio
        element(&[0x86], codec.as_bytes()),
        element(&[0x63, 0xA2], private),
        element(
            &[0xE1],
            &[
                element(&[0xB5], &rate.to_be_bytes()),
                element(&[0x9F], &[1]),        // channels
                element(&[0x62, 0x64], &[16]), // bits
            ]
            .concat(),
        ),
    ]
    .concat();
    let mut cluster = element(&[0xE7], &[0]);
    for (packet, seconds) in packets {
        let block = [&[0x81, 0, 0, 0], *packet].concat();
        let last = element(&[0x9B], &seconds.to_be_bytes());
        cluster.extend(element(&[0xA0], &[element(&[0xA1], &block), last].concat()));
    }
    let info = [
        element(&[0x2A, 0xD7, 0xB1], &1_000_000_000_u32.to_be_bytes()),
        element(&[0x4D, 0x80], b"test"), // muxing app
        element(&[0x57, 0x41], b"test"), // writing app
    ]
    .concat();
    let segment = [
        element(&[0x15, 0x49, 0xA9, 0x66], &info),
        element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &track)),
        element(&[0x1F, 0x43, 0xB6, 0x75], &cluster),
    ]
    .concat();
    [
        element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm")),
        element(&[0x18, 0x53, 0x80, 0x67], &segment),
    ]
    .concat()
}

/// Edge case: the packets of a file say how long it is, whatever they hold.
#[test]
fn a_clip_that_says_it_lasts_for_years_does_not_open() {
    let lasting = |seconds: u64| {
        let packet = [0, 32].repeat(8);
        webm("A_PCM/INT/LIT", &[], 1., &[(&packet, seconds)])
    };
    for most in [0, MAX_CLIP_SAMPLES] {
        let day = open(lasting(86_400), "webm", most).unwrap();
        assert!(day.duration() <= Duration::from_secs(86_400));
        for seconds in [u64::MAX, 100_000_000] {
            let sound = open(lasting(seconds), "webm", most);
            assert_eq!(
                sound.map(|s| s.duration()).unwrap_err(),
                ClipError::Unsupported
            );
        }
    }
}

/// An Ogg file with a page for each of `packets`, the headers first.
fn ogg(packets: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for (number, packet) in packets.iter().enumerate() {
        let kind = match number {
            0 => 2,
            _ if number + 1 == packets.len() => 4,
            _ => 0,
        };
        let frames = number.saturating_sub(2) as u64 * 128;
        let mut lacing = vec![255; packet.len() / 255];
        lacing.push((packet.len() % 255) as u8);
        let mut page = b"OggS\0".to_vec();
        page.push(kind);
        page.extend(frames.to_le_bytes());
        page.extend(7_u32.to_le_bytes()); // serial number
        page.extend((number as u32).to_le_bytes());
        page.extend([0; 4]); // checksum
        page.push(lacing.len() as u8);
        page.extend(lacing);
        page.extend(*packet);
        let sum = page.iter().fold(0_u32, |sum, byte| {
            (0..8).fold(sum ^ (u32::from(*byte) << 24), |sum, _| {
                (sum << 1) ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
            })
        });
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        out.extend(page);
    }
    out
}

/// Values of so many bits each, the lowest bit first.
#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: usize,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) -> &mut Self {
        for bit in 0..count {
            self.bytes.resize(self.used / 8 + 1, 0);
            self.bytes[self.used / 8] |= ((value >> bit & 1) as u8) << (self.used % 8);
            self.used += 1;
        }
        self
    }
}

/// The identification and the setup header of a silent Vorbis stream with
/// codebooks of `1 << bits` entries, each a vector of `dimensions` floats if
/// that is not 0.
fn vorbis_headers(codebooks: u32, bits: u32, dimensions: u32) -> [Vec<u8>; 2] {
    let mut first = b"\x01vorbis\0\0\0\0\x01".to_vec();
    first.extend(8_000_u32.to_le_bytes());
    first.extend([0; 12]); // bit rates
    first.extend([0x88, 1]); // blocks of 256 samples
    let mut setup = Bits::default();
    setup.put(codebooks - 1, 8);
    for _ in 0..codebooks {
        setup.put(0x56_4342, 24).put(dimensions.max(1), 16);
        setup.put(1 << bits, 24).put(1, 1); // in runs of one length
        setup.put(bits - 1, 5).put(1 << bits, bits + 1);
        if dimensions == 0 {
            setup.put(0, 4);
            continue;
        }
        // The vectors are made of as many 1-bit values as they need.
        setup.put(1, 4).put(0, 32).put(0, 32).put(0, 4).put(0, 1);
        let values = (1_u32..).take_while(|v| v.saturating_pow(dimensions) <= 1 << bits);
        setup.put(0, values.count() as u32);
    }
    setup.put(0, 6).put(0, 16); // time domain
    setup.put(0, 6).put(1, 16).put(0, 5).put(0, 2).put(1, 4); // a floor
    setup.put(0, 6).put(0, 16).put(0, 24).put(0, 24).put(0, 24); // a residue
    setup.put(0, 6).put(0, 8).put(0, 4);
    setup.put(0, 6).put(0, 16).put(0, 4).put(0, 24); // a mapping
    setup.put(0, 6).put(0, 1).put(0, 16).put(0, 16).put(0, 8); // a mode
    setup.put(1, 1);
    [first, [b"\x05vorbis", setup.bytes.as_slice()].concat()]
}

/// A tone of 0.1 seconds by libvorbis, in stereo.
#[test]
fn a_vorbis_clip_opens() {
    let bytes = include_bytes!("fixtures/tone.ogg");
    let sound = open(bytes.to_vec(), "ogg", MAX_CLIP_SAMPLES).unwrap();
    assert_eq!(sound.duration(), Duration::from_millis(100));
}

/// Edge case: every codebook is within the limits of one, and together they
/// are too large.
#[test]
fn a_vorbis_clip_with_too_many_large_tables_does_not_open() {
    let comment = b"\x03vorbis\0\0\0\0\0\0\0\0\x01";
    let opens = |codebooks, bits, dimensions| {
        let [first, setup] = vorbis_headers(codebooks, bits, dimensions);
        let ogg = ogg(&[&first, comment, &setup, &[0], &[0], &[0]]);
        let sizes = [2, first.len() as u8, comment.len() as u8];
        let private = [&sizes, first.as_slice(), comment, &setup].concat();
        let webm = webm("A_VORBIS", &private, 8_000., &[(&[0], 1), (&[0], 1)]);
        [open(ogg, "ogg", 0), open(webm, "webm", 0)].map(|sound| sound.map(|_| ()))
    };
    // About what encoders write.
    assert_eq!(opens(40, 8, 4), [Ok(()); 2]);
    assert_eq!(opens(2, 13, 8), [Ok(()); 2]);
    for (codebooks, bits, dimensions) in [(1, 17, 31), (8, 17, 0), (256, 12, 31)] {
        let tables = opens(codebooks, bits, dimensions);
        assert_eq!(tables, [Err(ClipError::Unsupported); 2]);
    }
}

/// A black WebP of `side` by `side` pixels in one colour. Every 4 by 4 block
/// of it uses the last of `groups` groups of codes.
fn webp(side: u32, groups: u32) -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0x2F, 8).put(side - 1, 14).put(side - 1, 14);
    bits.put(0, 1).put(0, 3); // alpha and version
    bits.put(0, 1).put(0, 1); // no transform, no colour cache
    bits.put(1, 1).put(0, 3).put(0, 1); // which group a block uses
    let last = groups - 1;
    for symbol in [last & 0xFF, last >> 8, 0, 0, 0] {
        bits.put(0b101, 3).put(symbol, 8); // a code of one symbol
    }
    for _ in 0..groups * 5 {
        bits.put(1, 4);
    }
    let mut data = bits.bytes;
    data.resize(data.len().next_multiple_of(2) + 8, 0);
    let size = (data.len() as u32).to_le_bytes();
    let riff = (data.len() as u32 + 12).to_le_bytes();
    [b"RIFF", &riff[..], b"WEBPVP8L", &size, &data].concat()
}

/// Edge case: there are fewer blocks than groups of codes.
#[test]
fn a_webp_has_no_more_groups_of_codes_than_blocks() {
    let opens = |side, groups| decode(&webp(side, groups), None).map(|_| ());
    assert_eq!(opens(4, 1), Ok(()));
    assert_eq!(opens(8, 4), Ok(()));
    assert_eq!(opens(1024, 4096), Ok(()));
    for (side, groups) in [(4, 2), (4, 65_536), (8, 5), (1024, 4097), (1024, 65_536)] {
        assert_eq!(
            opens(side, groups),
            Err(DecodeFailure::Corrupt),
            "{side} {groups}"
        );
    }
}
