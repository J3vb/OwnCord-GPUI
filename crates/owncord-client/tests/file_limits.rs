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
    file(&parts(codec, private, rate, packets))
}

/// What [`webm`] is made of: its description, its tracks and its cluster.
fn parts(codec: &str, private: &[u8], rate: f64, packets: &[(&[u8], u64)]) -> [Vec<u8>; 3] {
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
    [
        element(&[0x15, 0x49, 0xA9, 0x66], &info),
        element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &track)),
        element(&[0x1F, 0x43, 0xB6, 0x75], &cluster),
    ]
}

/// A WebM of `parts`.
fn file(parts: &[Vec<u8>]) -> Vec<u8> {
    [
        element(&[0x1A, 0x45, 0xDF, 0xA3], &element(&[0x42, 0x82], b"webm")),
        element(&[0x18, 0x53, 0x80, 0x67], &parts.concat()),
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

/// The parts of a WebM of one second.
fn a_second() -> [Vec<u8>; 3] {
    parts("A_PCM/INT/LIT", &[], 8., &[(&[0, 32].repeat(8), 1)])
}

/// The parts of a WebM count wherever they are, also when it was written
/// while it was recorded, with its end left open.
#[test]
fn a_webm_opens_whatever_the_order_of_its_parts() {
    let [info, tracks, cluster] = a_second();
    let void = element(&[0xEC], &[0; 9]);
    let index = element(&[0x1C, 0x53, 0xBB, 0x6B], &[]);
    let head = file(&[]).len() - 12;
    // The size of the element at `at` says that its end is open.
    let open_end = |mut bytes: Vec<u8>, at: usize| {
        bytes[at + 4..at + 12].copy_from_slice(&[1, 255, 255, 255, 255, 255, 255, 255]);
        bytes
    };
    let recorded = [info.clone(), tracks.clone(), open_end(cluster.clone(), 0)];
    for bytes in [
        file(&[info.clone(), tracks.clone(), cluster.clone()]),
        file(&[void, tracks.clone(), info.clone(), index, cluster.clone()]),
        file(&[cluster, info.clone(), tracks.clone()]),
        open_end(file(&recorded), head),
    ] {
        let sound = open(bytes, "webm", MAX_CLIP_SAMPLES).unwrap();
        assert_eq!(sound.duration(), Duration::from_secs(1));
    }
    let no_tracks = open(file(&[info]), "webm", MAX_CLIP_SAMPLES);
    assert_eq!(no_tracks.map(|_| ()), Err(ClipError::Unsupported));
}

/// The most memory this process has used so far, in kB.
#[cfg(target_os = "linux")]
fn most_used() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// Edge case: a small file whose tags name the same track over and over, and
/// one whose index names the same tags over and over.
#[test]
#[cfg(target_os = "linux")]
fn the_tags_of_a_webm_take_no_memory() {
    let [info, tracks, cluster] = a_second();
    let id = [0x12, 0x54, 0xC3, 0x67];
    let tags = |targets: &[u8], tag: &[u8]| {
        let targets = element(&[0x63, 0xC0], targets);
        element(&id, &element(&[0x73, 0x73], &[&targets, tag].concat()))
    };
    let track = element(&[0x63, 0xC5], &[1]);
    let name = element(&[0x45, 0xA3], b"TITLE");
    let short = element(&[0x67, 0xC8], &name);
    let targets = tags(&track.repeat(1_000), &short.repeat(1_000));

    let long = [name, element(&[0x44, 0x85], &[0; 100_000])].concat();
    let last = tags(&track, &element(&[0x67, 0xC8], &long));
    let index = |at: usize| {
        let at = element(&[0x53, 0xAC], &(at as u64).to_be_bytes());
        let entry = [element(&[0x53, 0xAB], &id), at].concat();
        element(
            &[0x11, 0x4D, 0x9B, 0x74],
            &element(&[0x4D, 0xBB], &entry).repeat(1_000),
        )
    };
    let before = [&index(0), &info, &tracks, &cluster]
        .map(Vec::len)
        .iter()
        .sum();

    let used = most_used().unwrap();
    for bytes in [
        file(&[info.clone(), tracks.clone(), targets, cluster.clone()]),
        file(&[index(before), info, tracks, cluster, last]),
    ] {
        assert!(bytes.len() < 200_000, "{}", bytes.len());
        let sound = open(bytes, "webm", MAX_CLIP_SAMPLES).unwrap();
        assert_eq!(sound.duration(), Duration::from_secs(1));
        let more = most_used().unwrap() - used;
        assert!(more < 16_000, "{more} kB");
    }
}

/// A page of an Ogg file with its checksum.
fn summed(mut page: Vec<u8>) -> Vec<u8> {
    page[22..26].fill(0);
    let sum = page.iter().fold(0_u32, |sum, byte| {
        (0..8).fold(sum ^ (u32::from(*byte) << 24), |sum, _| {
            (sum << 1) ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
        })
    });
    page[22..26].copy_from_slice(&sum.to_le_bytes());
    page
}

/// A page of the Ogg stream `serial`: the marks of the page, its number, the
/// frames up to its end, and the one packet in it.
fn page(serial: u32, kind: u8, number: u32, frames: u64, packet: &[u8]) -> Vec<u8> {
    let mut lacing = vec![255; packet.len() / 255];
    lacing.push((packet.len() % 255) as u8);
    let mut page = b"OggS\0".to_vec();
    page.push(kind);
    page.extend(frames.to_le_bytes());
    page.extend(serial.to_le_bytes());
    page.extend(number.to_le_bytes());
    page.extend([0; 4]); // checksum
    page.push(lacing.len() as u8);
    page.extend(lacing);
    page.extend(packet);
    summed(page)
}

/// An Ogg file with a page for each of `packets`, the headers first.
fn ogg(packets: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for (number, packet) in (0..).zip(packets) {
        let kind = match number {
            0 => 2,
            _ if number as usize + 1 == packets.len() => 4,
            _ => 0,
        };
        let frames = u64::from(number).saturating_sub(2) * 128;
        out.extend(page(7, kind, number, frames, packet));
    }
    out
}

/// The pages of an Opus stream with packets of 20 ms that hold no sound: its
/// first page, its tags, and `packets` pages of sound.
fn opus(tags: &[u8], packets: u32) -> [Vec<u8>; 3] {
    let head = b"OpusHead\x01\x01\0\0\x80\xBB\0\0\0\0\0";
    let sound = (0..packets).flat_map(|n| {
        let kind = if n + 1 == packets { 4 } else { 0 };
        page(7, kind, n + 9, u64::from(n + 1) * 960, &[0x78])
    });
    let sound = sound.collect();
    [page(7, 2, 0, 0, head), tag_pages(tags), sound]
}

/// The tags of an Opus stream, over as many pages as they need.
fn tag_pages(tags: &[u8]) -> Vec<u8> {
    let packet = [b"OpusTags\0\0\0\0", tags].concat();
    let mut out = Vec::new();
    for (number, part) in (1..).zip(packet.chunks(255 * 200)) {
        let kind = u8::from(number > 1);
        let mut page = page(7, kind, number, 0, part);
        if part.len() == 255 * 200 {
            // The packet goes on in the next page.
            page = unfinished(page);
        }
        out.extend(page);
    }
    out
}

/// `page` without the size that ends its packet.
fn unfinished(mut page: Vec<u8>) -> Vec<u8> {
    page[26] -= 1;
    page.remove(27 + usize::from(page[26]));
    summed(page)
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

/// The length of an Ogg clip of `parts`, in ms.
fn ogg_ms(parts: &[&[u8]]) -> Result<u128, ClipError> {
    open(parts.concat(), "ogg", MAX_CLIP_SAMPLES).map(|s| s.duration().as_millis())
}

/// The sound of an Ogg file plays whatever is between its pages.
#[test]
fn an_ogg_plays_its_first_sound() {
    let [first, tags, sound] = opus(&[0; 4], 5);
    assert_eq!(ogg_ms(&[&first, &tags, &sound]), Ok(100));

    let other = page(8, 2, 0, 0, b"another stream");
    let more = page(8, 0, 1, 960, b"of something else");
    let long = [
        &1_u32.to_le_bytes()[..],
        &70_000_u32.to_le_bytes(),
        &[b'='; 70_000],
    ]
    .concat();
    let long = tag_pages(&long);
    let junk = b"OggS and nothing";
    assert_eq!(
        ogg_ms(&[&other, &first, &more, &long, junk, &sound, &more]),
        Ok(100)
    );
    // A second stream after the first one is another recording.
    let again = [&first, &tags, &sound].map(Vec::as_slice).concat();
    assert_eq!(ogg_ms(&[&again, &again]), Ok(100));
    for no_sound in [&[&other[..], &more][..], &[&first, &other], &[&first]] {
        assert_eq!(ogg_ms(no_sound), Err(ClipError::Unsupported));
    }
}

/// Edge case: heads that promise a long page, one right after the other. Each
/// looks like a page until all of it was read.
#[test]
fn an_ogg_ends_where_most_of_it_is_no_page() {
    let [first, tags, sound] = opus(&[0; 4], 5);
    let mut fake = b"OggS\0\0".to_vec();
    fake.resize(27, 0xFF);
    let (before, after) = sound.split_at(sound.len() / 5 * 2);
    let few = fake.repeat(1);
    assert_eq!(ogg_ms(&[&first, &tags, before, &few, after]), Ok(100));
    let many = [fake.repeat(4_000), vec![0; 70_000]].concat();
    assert_eq!(ogg_ms(&[&first, &tags, before, &many, after]), Ok(40));
}

/// The sound of a WAV plays without what else the file says.
#[test]
fn a_wav_plays_without_its_notes() {
    let format = b"fmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0";
    let data = [b"data\0\x7D\0\0", [0; 32_000].as_slice()].concat();
    let notes = b"LIST\x0D\0\0\0INFOINAM\x01\0\0\0a\0";
    let ms = |parts: &[&[u8]]| {
        let chunks = parts.concat();
        let size = (chunks.len() as u32 + 4).to_le_bytes();
        let wav = [b"RIFF", &size[..], b"WAVE", &chunks].concat();
        open(wav, "wav", MAX_CLIP_SAMPLES).map(|s| s.duration().as_millis())
    };
    assert_eq!(ms(&[format, &data]), Ok(2_000));
    assert_eq!(
        ms(&[notes, format, b"junk\0\0\0\0", &data, notes]),
        Ok(2_000)
    );
    for broken in [
        &[format.as_slice()][..],
        &[&data],
        &[b"junk\xFF\xFF\xFF\xFF", format, &data],
    ] {
        assert_eq!(ms(broken), Err(ClipError::Unsupported));
    }
}

/// Edge case: tags, notes and streams that hold almost nothing, by the
/// hundred thousand.
#[test]
#[cfg(target_os = "linux")]
fn what_is_no_sound_takes_no_memory() {
    let [first, tags, sound] = opus(&[0; 4], 5);
    let streams: Vec<u8> = (100..100_100).flat_map(|n| page(n, 2, 0, 0, &[])).collect();
    let count = 500_000_u32;
    let notes = [
        &count.to_le_bytes()[..],
        &b"\x02\0\0\0a=".repeat(count as usize),
    ]
    .concat();
    let ogg = |parts: &[&[u8]]| (parts.concat(), "ogg");
    let format = b"fmt \x10\0\0\0\x01\0\x01\0\x40\x1F\0\0\x80\x3E\0\0\x02\0\x10\0";
    let list = [b"INFO".to_vec(), b"INAM\0\0\0\0".repeat(count as usize)].concat();
    let wav = [
        b"RIFF\xFF\xFF\xFF\xFFWAVE",
        format.as_slice(),
        b"LIST",
        &(list.len() as u32).to_le_bytes(),
        &list,
        b"data\x04\0\0\0\0\0\0\0",
    ];
    let files = [
        ogg(&[&streams, &first, &tags, &sound]),
        ogg(&[&first, &tag_pages(&notes), &sound]),
        (wav.concat(), "wav"),
    ];
    for (bytes, kind) in files {
        let used = most_used().unwrap();
        let size = bytes.len() as u64 / 1024;
        assert!(open(bytes, kind, MAX_CLIP_SAMPLES).is_ok(), "{kind}");
        let more = most_used().unwrap() - used;
        assert!(more < size + 4_000, "{kind}: {more} kB for {size}");
    }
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
