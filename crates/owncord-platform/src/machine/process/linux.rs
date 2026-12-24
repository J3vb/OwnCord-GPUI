//! The Linux side: the memory in use and the file for the error output.

use super::ErrorFile;

pub(super) fn memory_bytes() -> Option<u64> {
    // Fields: total, resident, shared, ... in pages.
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf reads one system constant and takes no pointers.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    pages.checked_mul(u64::try_from(page).ok()?)
}

/// Linux only: a Windows program without a console has no error output that
/// a library's C runtime would follow.
impl ErrorFile {
    /// Sends what this process and the libraries in it write to standard
    /// error into a new file, unless a terminal shows it. Returns whether it
    /// goes there now.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened, kept to its owner or put in place.
    pub fn start(&self) -> std::io::Result<bool> {
        use std::io::IsTerminal as _;

        if std::io::stderr().is_terminal() {
            return Ok(false);
        }
        self.next()?;
        Ok(true)
    }

    /// Goes on in a new file when the one in use is too large. Call it now
    /// and then after [`Self::start`] returned true.
    ///
    /// # Errors
    ///
    /// As [`Self::start`].
    pub fn check_size(&self) -> std::io::Result<()> {
        use std::os::fd::AsFd as _;

        // Asks the file that is written, not its name: a user may have
        // deleted that.
        let written = std::fs::File::from(std::io::stderr().as_fd().try_clone_to_owned()?);
        if written.metadata()?.len() > self.max {
            self.next()?;
        }
        Ok(())
    }

    fn next(&self) -> std::io::Result<()> {
        use std::os::fd::AsRawFd as _;

        let file = self.open_next()?;
        // SAFETY: both are open descriptors of this process; dup2 replaces
        // standard error in one step and `file` closes only its own number.
        if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn open_next(&self) -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt as _;

        let full = std::fs::metadata(&self.path).is_ok_and(|m| m.len() > 0);
        let moved = !full || std::fs::rename(&self.path, &self.older).is_ok();
        // Appends: programs started from here write to it too.
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.path)?;
        crate::restrict_to_owner(&self.path)?;
        if !moved {
            file.set_len(0)?;
        }
        Ok(file)
    }
}
