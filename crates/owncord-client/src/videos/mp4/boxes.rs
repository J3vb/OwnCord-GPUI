//! The boxes an MP4 is made of, and the numbers in them.

use crate::videos::VideoError;
use crate::videos::file::VideoFile;

/// Reads the numbers of a box one after the other.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fields<'a>(pub(super) &'a [u8]);

impl<'a> Fields<'a> {
    pub(super) fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*first)
    }

    pub(super) fn u8(&mut self) -> Option<u8> {
        self.take().map(u8::from_be_bytes)
    }

    pub(super) fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_be_bytes)
    }

    pub(super) fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_be_bytes)
    }

    pub(super) fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_be_bytes)
    }

    /// Four bytes when `short`, else eight.
    pub(super) fn either(&mut self, short: bool) -> Option<u64> {
        if short {
            self.u32().map(u64::from)
        } else {
            self.u64()
        }
    }

    pub(super) fn name(&mut self) -> Option<[u8; 4]> {
        self.take()
    }

    pub(super) fn skip(&mut self, bytes: usize) {
        self.0 = self.0.get(bytes..).unwrap_or_default();
    }

    pub(super) fn rest(self) -> &'a [u8] {
        self.0
    }
}

/// The version and flags a box starts with, and the fields after them.
pub(super) fn full(body: &[u8]) -> Option<(u8, u32, Fields<'_>)> {
    let mut at = Fields(body);
    let first = at.u32()?;
    Some(((first >> 24) as u8, first & 0x00FF_FFFF, at))
}

/// The boxes in a box: their names and what they hold. A box that says it is
/// larger than what is left ends there; one that is no box ends them.
pub(super) struct Boxes<'a>(pub(super) &'a [u8]);

impl<'a> Iterator for Boxes<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let mut at = Fields(self.0);
        let size = at.u32()?;
        let name = at.name()?;
        let (head, size) = match size {
            0 => (8, self.0.len()),
            1 => (16, usize::try_from(at.u64()?).ok()?),
            size => (8, usize::try_from(size).ok()?),
        };
        let size = size.min(self.0.len());
        let body = self.0.get(head..size)?;
        self.0 = self.0.get(size..)?;
        Some((name, body))
    }
}

/// What the box at the end of `path` holds, the first one of each name.
pub(super) fn find<'a>(mut body: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    for step in path {
        body = Boxes(body).find(|(name, _)| name == *step)?.1;
    }
    Some(body)
}

/// A box of the file itself.
pub(super) struct Outer {
    pub(super) name: [u8; 4],
    body: u64,
    pub(super) end: u64,
}

impl Outer {
    /// What it holds, when that is at most `most` bytes.
    pub(super) fn read(&self, file: &VideoFile, most: u64) -> Result<Vec<u8>, VideoError> {
        let len = self.end - self.body;
        if len > most {
            return Err(VideoError::Unsupported);
        }
        file.read(self.body, len)
    }
}

/// The box of the file at `at`; `None` at its end, or where it was cut short.
pub(super) fn outer(file: &VideoFile, at: u64) -> Result<Option<Outer>, VideoError> {
    let left = file.len().saturating_sub(at);
    let head = file.read(at, left.min(16))?;
    let mut fields = Fields(&head);
    let (Some(size), Some(name)) = (fields.u32(), fields.name()) else {
        return Ok(None);
    };
    let (head, size) = match size {
        0 => (8, left),
        1 => (16, fields.u64().unwrap_or(0)),
        size => (8, u64::from(size)),
    };
    // The pictures of a file that was cut short play up to there.
    let size = if name == *b"mdat" {
        size.min(left)
    } else {
        size
    };
    Ok((head..=left).contains(&size).then(|| Outer {
        name,
        body: at + head,
        end: at + size,
    }))
}
