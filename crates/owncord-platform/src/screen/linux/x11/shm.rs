//! Memory that the X server and this app share, so that a picture is not
//! sent over the connection.

use std::os::fd::AsRawFd as _;
use std::ptr::NonNull;

use x11rb::connection::Connection as _;
use x11rb::protocol::shm::{ConnectionExt as _, Seg};
use x11rb::rust_connection::RustConnection;

/// A piece of shared memory. It is taken down with the connection, or by
/// [`Self::forget`].
pub(super) struct Memory {
    pub(super) segment: Seg,
    start: NonNull<u8>,
    length: usize,
}

impl Memory {
    /// `None` when the server cannot share memory with us: it is another
    /// computer, or old.
    pub(super) fn new(x: &RustConnection, length: usize) -> Option<Self> {
        let segment = x.generate_id().ok()?;
        let bytes = u32::try_from(length).ok().filter(|l| *l > 0)?;
        let file = x
            .shm_create_segment(segment, bytes, false)
            .ok()?
            .reply()
            .ok()?
            .shm_fd;
        // SAFETY: a new mapping, of a file the server just made this long.
        let start = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        let start = NonNull::new(start.cast::<u8>()).filter(|_| start != libc::MAP_FAILED);
        let Some(start) = start else {
            let _ = x.shm_detach(segment);
            return None;
        };
        Some(Self {
            segment,
            start,
            length,
        })
    }

    pub(super) fn length(&self) -> usize {
        self.length
    }

    pub(super) fn forget(self, x: &RustConnection) {
        let _ = x.shm_detach(self.segment);
    }

    pub(super) fn bytes(&self) -> &[u8] {
        // SAFETY: mapped for as long as `self` lives. The server writes only
        // while it answers a request for a picture, for which `Capture` has
        // itself exclusively and waits.
        unsafe { std::slice::from_raw_parts(self.start.as_ptr(), self.length) }
    }

    pub(super) fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as above, and `self` is borrowed exclusively.
        unsafe { std::slice::from_raw_parts_mut(self.start.as_ptr(), self.length) }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: mapped in `new` with this length, and not used after this.
        let _ = unsafe { libc::munmap(self.start.as_ptr().cast(), self.length) };
    }
}
