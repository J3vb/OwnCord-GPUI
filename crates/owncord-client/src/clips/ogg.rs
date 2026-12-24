//! The pages of an Ogg file that its sound needs (RFC 3533, RFC 7845), so
//! that nothing else in the file reaches the reader: tags and streams take
//! far more memory there than they do in the file, and what only looks like a
//! page takes far more time.

use std::ops::Range;

use symphonia::core::checksum::Crc32;
use symphonia::core::io::Monitor as _;

use super::decode::ClipError;

const MARK: &[u8] = b"OggS";
/// The head of a page, up to the sizes of what it holds.
const HEAD: usize = 27;
/// Marks of a page: it goes on with a packet, and it is the first or the last
/// of its stream.
const CONTINUED: u8 = 1;
const FIRST: u8 = 2;
const LAST: u8 = 4;

/// The largest setup header of a Vorbis stream. Encoders write a few kB.
const MAX_SETUP: usize = 1024 * 1024;

/// Whether `file` is an Ogg file.
pub(super) fn is_ogg(file: &[u8]) -> bool {
    file.starts_with(MARK)
}

/// `file` with only the pages of its first Opus or Vorbis stream, without the
/// tags of that stream.
pub(super) fn sound_only(mut file: Vec<u8>) -> Result<Vec<u8>, ClipError> {
    let mut pages = Pages::default();
    let (first, codec) = loop {
        let page = pages.next(&file).ok_or(ClipError::Unsupported)?;
        let codec = Codec::of(file.get(page.body.clone()).unwrap_or_default());
        if let Some(codec) = codec.filter(|_| page.is(FIRST)) {
            break (page, codec);
        }
    };
    let packets = match codec {
        Codec::Opus => vec![b"OpusTags\0\0\0\0\0\0\0\0".to_vec()],
        Codec::Vorbis => {
            let setup = vorbis_setup(&file, &mut pages, first.serial)?;
            vec![b"\x03vorbis\0\0\0\0\0\0\0\0\x01".to_vec(), setup]
        }
    };
    if codec == Codec::Opus {
        while !pages.of(&file, first.serial)?.ends_a_packet(&file) {}
    }
    let mut head = file.get(first.range()).unwrap_or_default().to_vec();
    write_pages(&mut head, first.serial, &packets);

    let start = pages.at;
    let mut end = start;
    while let Some(page) = pages.next(&file) {
        if page.serial != first.serial {
            continue;
        }
        if page.is(FIRST) {
            break;
        }
        if codec == Codec::Vorbis && page.starts_a_header(&file) {
            return Err(ClipError::Unsupported);
        }
        let range = page.range();
        let size = range.len();
        file.copy_within(range, end);
        end += size;
        if page.is(LAST) {
            break;
        }
    }
    file.truncate(end);
    file.splice(..start, head);
    Ok(file)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Codec {
    Opus,
    Vorbis,
}

impl Codec {
    /// The codec of the stream whose first page holds `body`.
    fn of(body: &[u8]) -> Option<Self> {
        if body.starts_with(b"OpusHead") {
            Some(Self::Opus)
        } else if body.starts_with(b"\x01vorbis") {
            Some(Self::Vorbis)
        } else {
            None
        }
    }
}

/// The setup header of the Vorbis stream `serial`, which comes after its tags.
fn vorbis_setup(file: &[u8], pages: &mut Pages, serial: u32) -> Result<Vec<u8>, ClipError> {
    let mut setup = Vec::new();
    let mut in_setup = false;
    loop {
        let page = pages.of(file, serial)?;
        for (part, ends) in page.parts(file) {
            if in_setup {
                if setup.len() + part.len() > MAX_SETUP {
                    return Err(ClipError::Unsupported);
                }
                setup.extend_from_slice(file.get(part).unwrap_or_default());
                if ends {
                    return Ok(setup);
                }
            }
            in_setup |= ends;
        }
    }
}

/// Writes `packets` as the pages after the first one of the stream `serial`.
fn write_pages(out: &mut Vec<u8>, serial: u32, packets: &[Vec<u8>]) {
    let mut sizes = Vec::new();
    for packet in packets {
        sizes.resize(sizes.len() + packet.len() / 255, 255);
        sizes.push((packet.len() % 255) as u8);
    }
    let data = packets.concat();
    let mut data = data.as_slice();
    let mut open = false;
    for (number, sizes) in (1_u32..).zip(sizes.chunks(255)) {
        let start = out.len();
        out.extend_from_slice(MARK);
        out.extend([0, if open { CONTINUED } else { 0 }]);
        out.extend([0; 8]); // no sound yet
        out.extend(serial.to_le_bytes());
        out.extend(number.to_le_bytes());
        out.extend([0; 4]); // the checksum
        out.push(sizes.len() as u8);
        out.extend_from_slice(sizes);
        let size = sizes.iter().map(|s| usize::from(*s)).sum();
        let (body, rest) = data.split_at_checked(size).unwrap_or((data, &[]));
        out.extend_from_slice(body);
        data = rest;
        open = sizes.last() == Some(&255);

        let sum = checksum(out.get(start..).unwrap_or_default()).to_le_bytes();
        if let Some(place) = out.get_mut(start + 22..start + 26) {
            place.copy_from_slice(&sum);
        }
    }
}

/// The checksum of a page, whose own place in it counts as 0.
fn checksum(page: &[u8]) -> u32 {
    let mut sum = Crc32::new(0);
    let (head, rest) = page.split_at_checked(22).unwrap_or((page, &[]));
    sum.process_buf_bytes(head);
    sum.process_buf_bytes(&[0; 4]);
    sum.process_buf_bytes(rest.get(4..).unwrap_or_default());
    sum.crc()
}

/// The whole pages of a file, one after the other.
#[derive(Default)]
struct Pages {
    /// Where the next one is looked for.
    at: usize,
    /// How much was read of what turned out to be no page.
    wasted: usize,
}

impl Pages {
    /// The next page, whatever is before it. A file in which most of what
    /// looks like a page is none ends there.
    fn next(&mut self, file: &[u8]) -> Option<Page> {
        while self.wasted <= file.len() {
            let rest = file.get(self.at..)?;
            self.at += rest.windows(MARK.len()).position(|w| w == MARK)?;
            let Some(page) = Page::at(file, self.at) else {
                self.at += 1;
                continue;
            };
            let bytes = file.get(page.range())?;
            if bytes.get(22..26) == Some(&checksum(bytes).to_le_bytes()) {
                self.at = page.body.end;
                return Some(page);
            }
            self.wasted += bytes.len();
            self.at += 1;
        }
        None
    }

    /// The next page of the stream `serial`, which has begun already.
    fn of(&mut self, file: &[u8], serial: u32) -> Result<Page, ClipError> {
        loop {
            let page = self.next(file).ok_or(ClipError::Unsupported)?;
            if page.serial == serial {
                return if page.is(FIRST) {
                    Err(ClipError::Unsupported)
                } else {
                    Ok(page)
                };
            }
        }
    }
}

struct Page {
    start: usize,
    body: Range<usize>,
    flags: u8,
    serial: u32,
}

impl Page {
    /// What says that it is a page at `start`, when all of it is there.
    fn at(file: &[u8], start: usize) -> Option<Self> {
        let sizes = start.checked_add(HEAD)?;
        let head = file.get(start..sizes)?;
        let &[version, flags] = head.get(4..)?.first_chunk()?;
        let serial = u32::from_le_bytes(*head.get(14..)?.first_chunk()?);
        let body = sizes.checked_add(usize::from(*head.get(26)?))?;
        let size = file.get(sizes..body)?.iter().map(|s| usize::from(*s)).sum();
        let end = body.checked_add(size)?;
        let known = version == 0 && flags <= CONTINUED | FIRST | LAST;
        (known && end <= file.len()).then_some(Self {
            start,
            body: body..end,
            flags,
            serial,
        })
    }

    fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    fn range(&self) -> Range<usize> {
        self.start..self.body.end
    }

    /// The parts of packets it holds, and whether the packet ends with each.
    fn parts<'a>(&self, file: &'a [u8]) -> impl Iterator<Item = (Range<usize>, bool)> + use<'a> {
        let sizes = file.get(self.start + HEAD..self.body.start);
        let mut at = self.body.start;
        sizes
            .unwrap_or_default()
            .split_inclusive(|size| *size < 255)
            .map(move |sizes| {
                let start = at;
                at += sizes.iter().map(|s| usize::from(*s)).sum::<usize>();
                (start..at, sizes.last().is_some_and(|size| *size < 255))
            })
    }

    fn ends_a_packet(&self, file: &[u8]) -> bool {
        self.parts(file).any(|(_, ends)| ends)
    }

    /// Whether a header of a Vorbis stream starts in it, and not only sound.
    fn starts_a_header(&self, file: &[u8]) -> bool {
        self.parts(file)
            .skip(usize::from(self.is(CONTINUED)))
            .any(|(part, _)| file.get(part.start).is_some_and(|b| b & 1 == 1) && !part.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A setup header of any size is written and read as it was.
    #[test]
    fn a_large_header_goes_over_several_pages() {
        for size in [1, 254, 255, 256, 255 * 255 - 17, 255 * 255, 200_000] {
            let setup: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
            let mut file = Vec::new();
            write_pages(&mut file, 7, &[b"tags".to_vec(), setup.clone()]);
            let mut pages = Pages::default();
            assert_eq!(vorbis_setup(&file, &mut pages, 7), Ok(setup), "{size}");
            assert_eq!((pages.at, pages.wasted), (file.len(), 0));
        }
    }

    /// Edge case: a stream whose tags or setup do not end, or are too large.
    #[test]
    fn a_header_that_does_not_end_is_refused() {
        let mut file = Vec::new();
        write_pages(&mut file, 7, &[b"tags".to_vec(), vec![1; MAX_SETUP + 1]]);
        for file in [&file, &file[..200_000], &[]] {
            let setup = vorbis_setup(file, &mut Pages::default(), 7);
            assert_eq!(setup, Err(ClipError::Unsupported));
        }
    }
}
