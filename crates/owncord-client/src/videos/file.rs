//! A video's file while it arrives: what is there can be read, and a read of
//! what is not there yet waits for it. The loader ([`super::load`]) asks what
//! to fetch next: first what a read waits for, then a stretch after the last
//! place read.

use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use tokio::sync::Notify;

use super::VideoError;

/// The file is kept in pieces of this many bytes.
pub(super) const PIECE: u64 = 64 * 1024;

/// The most bytes one fetch asks for.
pub(super) const RUN: u64 = 1024 * 1024;

/// The most bytes kept, and how much of what was read stays when there is
/// more: another reader may be a little behind.
const KEPT: usize = (128 * 1024 * 1024 / PIECE) as usize;
const BEHIND: u64 = 16 * 1024 * 1024;

/// A file of which some pieces are there.
pub struct VideoFile {
    len: u64,
    /// How much is fetched past the last place read before anything asks.
    ahead: u64,
    state: Mutex<State>,
    arrived: Condvar,
    asked: Notify,
}

struct State {
    pieces: Vec<Option<Arc<[u8]>>>,
    /// The first missing piece of each read that waits.
    waiting: Vec<usize>,
    /// How many of them are there.
    there: usize,
    /// Where the last read ended.
    read: u64,
    end: Option<VideoError>,
}

impl VideoFile {
    /// A file of `len` bytes of which nothing is there.
    pub fn new(len: u64, ahead: u64) -> Self {
        let pieces = usize::try_from(len.div_ceil(PIECE)).unwrap_or(0);
        Self {
            len,
            ahead,
            state: Mutex::new(State {
                pieces: vec![None; pieces],
                waiting: Vec::new(),
                there: 0,
                read: 0,
                end: None,
            }),
            arrived: Condvar::new(),
            asked: Notify::new(),
        }
    }

    /// A file that is there whole.
    pub fn whole(bytes: &[u8]) -> Self {
        let file = Self::new(bytes.len() as u64, 0);
        file.put(0, bytes);
        file
    }

    /// Its size.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether it has no bytes.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether a read waits for bytes that did not arrive yet.
    pub fn is_waiting(&self) -> bool {
        !self.lock().waiting.is_empty()
    }

    /// Ends every read that waits, now and later, with `why`. Reads of what
    /// is there still work.
    pub fn stop(&self, why: VideoError) {
        self.lock().end.get_or_insert(why);
        self.arrived.notify_all();
        self.asked.notify_waiters();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `bytes`, which start at `at`. Only whole pieces count, and the
    /// last one of the file.
    pub(super) fn put(&self, at: u64, bytes: &[u8]) {
        let skip = at.next_multiple_of(PIECE) - at;
        let first = at.saturating_add(skip) / PIECE;
        let bytes = usize::try_from(skip)
            .ok()
            .and_then(|skip| bytes.get(skip..))
            .unwrap_or_default();
        let mut state = self.lock();
        for (ix, piece) in (first..).zip(bytes.chunks(PIECE as usize)) {
            let slot = usize::try_from(ix)
                .ok()
                .and_then(|ix| state.pieces.get_mut(ix));
            let Some(slot) = slot else { break };
            if piece.len() as u64 == self.len.saturating_sub(ix * PIECE).min(PIECE)
                && slot.is_none()
            {
                *slot = Some(Arc::from(piece));
                state.there += 1;
            }
        }
        state.trim();
        drop(state);
        self.arrived.notify_all();
    }

    /// What to fetch next, in whole pieces; `None` when nothing is needed.
    pub(super) fn wanted(&self) -> Option<Range<u64>> {
        let state = self.lock();
        let missing = |ix: usize| matches!(state.pieces.get(ix), Some(None));
        let from = usize::try_from(state.read / PIECE).ok()?;
        let until = state.read.saturating_add(self.ahead).div_ceil(PIECE);
        let until = usize::try_from(until).ok()?;
        let first = (state.waiting.iter().copied().find(|ix| missing(*ix)))
            .or_else(|| (from..until).find(|ix| missing(*ix)))?;
        let most = (RUN / PIECE) as usize;
        let count = (first..first + most).take_while(|ix| missing(*ix)).count();
        let start = first as u64 * PIECE;
        Some(start..(start + count as u64 * PIECE).min(self.len))
    }

    /// Whether a read waits for something outside `range`, and nothing in it.
    pub(super) fn left(&self, range: &Range<u64>) -> bool {
        let state = self.lock();
        let within = |ix: &usize| range.contains(&(*ix as u64 * PIECE));
        !state.waiting.is_empty() && !state.waiting.iter().any(within)
    }

    /// Resolves when a read starts to wait or moves on, or the file is
    /// stopped.
    pub(super) async fn asked(&self) {
        self.asked.notified().await;
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.lock().end.is_some()
    }

    /// The `len` bytes at `at`, once they are there. Blocks: never call it on
    /// the UI thread or on an async one.
    pub(super) fn read(&self, at: u64, len: u64) -> Result<Vec<u8>, VideoError> {
        let end = at.checked_add(len).filter(|end| *end <= self.len);
        let end = end.ok_or(VideoError::Corrupt)?;
        let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        let mut state = self.lock();
        while at + (out.len() as u64) < end {
            let place = at + out.len() as u64;
            let ix = (place / PIECE) as usize;
            if let Some(Some(piece)) = state.pieces.get(ix) {
                let from = (place % PIECE) as usize;
                let left = (end - place).min(PIECE) as usize;
                let part = piece.get(from..).unwrap_or_default();
                out.extend_from_slice(part.get(..left).unwrap_or(part));
                continue;
            }
            if let Some(why) = state.end {
                return Err(why);
            }
            state.waiting.push(ix);
            self.asked.notify_one();
            state = (self.arrived.wait(state)).unwrap_or_else(PoisonError::into_inner);
            if let Some(mine) = state.waiting.iter().position(|w| *w == ix) {
                state.waiting.swap_remove(mine);
            }
        }
        if state.read / PIECE != end / PIECE {
            self.asked.notify_one();
        }
        state.read = end;
        Ok(out)
    }
}

impl State {
    /// Lets go of what was read longest ago, or is furthest ahead, when more
    /// is there than is kept. It is fetched again when it is read again.
    fn trim(&mut self) {
        let from = usize::try_from(self.read.saturating_sub(BEHIND) / PIECE).unwrap_or(0);
        let from = from.min(self.pieces.len());
        let needed = from + KEPT / 2;
        let (before, after) = self.pieces.split_at_mut(from);
        let far = after.iter_mut().skip(needed - from).rev();
        for slot in before.iter_mut().chain(far) {
            if self.there <= KEPT {
                return;
            }
            self.there -= usize::from(slot.take().is_some());
        }
    }
}

impl std::fmt::Debug for VideoFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let there = self.lock().pieces.iter().flatten().count();
        f.debug_struct("VideoFile")
            .field("len", &self.len)
            .field("pieces", &there)
            .finish_non_exhaustive()
    }
}

/// Bytes of our own, then the file from a place on, read from front to back.
pub(super) struct Joined {
    head: io::Cursor<Vec<u8>>,
    file: Arc<VideoFile>,
    at: u64,
}

impl Joined {
    pub(super) fn new(head: Vec<u8>, file: Arc<VideoFile>, at: u64) -> Self {
        Self {
            head: io::Cursor::new(head),
            file,
            at,
        }
    }
}

impl Read for Joined {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let some = self.head.read(buf)?;
        if some > 0 || buf.is_empty() {
            return Ok(some);
        }
        let left = self.file.len().saturating_sub(self.at);
        // Up to the end of a piece: a read never waits for more than it needs.
        let len = (buf.len() as u64).min(left).min(PIECE - self.at % PIECE);
        let bytes = self.file.read(self.at, len);
        let bytes = bytes.map_err(|_| io::Error::other("the file stopped"))?;
        if let Some(out) = buf.get_mut(..bytes.len()) {
            out.copy_from_slice(&bytes);
        }
        self.at += bytes.len() as u64;
        Ok(bytes.len())
    }
}

impl Seek for Joined {
    fn seek(&mut self, _: SeekFrom) -> io::Result<u64> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl symphonia::core::io::MediaSource for Joined {
    fn is_seekable(&self) -> bool {
        false
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}
