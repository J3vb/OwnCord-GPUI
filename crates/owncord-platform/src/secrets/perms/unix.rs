//! Unix: file modes, set and read through a handle that follows no link.

use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

const FILE_MODE: u32 = 0o600;
const DIR_MODE: u32 = 0o700;

/// Opens `path` itself, never a symbolic link's target (`O_NOFOLLOW`
/// fails with `ELOOP`), without blocking on a FIFO. Mode checks and
/// changes then go through this handle (`fstat`, `fchmod`), so the
/// object checked is the object changed.
fn open_no_follow(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
}

fn mode_for(meta: &Metadata) -> u32 {
    if meta.is_dir() { DIR_MODE } else { FILE_MODE }
}

pub(super) fn restrict_to_owner(path: &Path) -> io::Result<()> {
    let file = open_no_follow(path)?;
    let mode = mode_for(&file.metadata()?);
    // `File::set_permissions` is `fchmod` on the open handle.
    file.set_permissions(std::fs::Permissions::from_mode(mode))
}

pub(super) fn is_restricted(path: &Path) -> io::Result<bool> {
    let meta = open_no_follow(path)?.metadata()?;
    Ok(meta.permissions().mode() & 0o7777 == mode_for(&meta))
}

pub(super) fn is_owner_only(path: &Path) -> io::Result<bool> {
    let file = open_no_follow(path)?;
    Ok(file.metadata()?.permissions().mode() & 0o077 == 0)
}
