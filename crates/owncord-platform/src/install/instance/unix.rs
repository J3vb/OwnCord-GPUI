//! Unix single instance: `flock` on a lock file and a Unix socket, both in
//! a 0700 directory of the user (G-264).

use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _,
};
use std::path::{Path, PathBuf};

use tokio::net::{UnixListener, UnixStream};

use super::{InstanceError, InstanceOptions};

/// Longest socket path `sockaddr_un` holds, with its terminating zero.
const MAX_SOCKET_PATH: usize = 107;

#[derive(Debug, Clone)]
pub(super) struct Paths {
    lock: PathBuf,
    socket: PathBuf,
    /// The second lock, in the data folder.
    data: Option<PathBuf>,
}

impl Paths {
    pub(super) fn new(options: &InstanceOptions) -> Result<Self, InstanceError> {
        let dir = match &options.dir {
            Some(d) => d.clone(),
            None => default_parent()?.join(&options.name),
        };
        private_dir(&dir)?;
        let socket = dir.join("instance.sock");
        if socket.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(InstanceError::NoDir);
        }
        Ok(Self {
            lock: dir.join("instance.lock"),
            socket,
            data: options.data.clone(),
        })
    }
}

/// `$XDG_RUNTIME_DIR`, else the user's data directory.
fn default_parent() -> Result<PathBuf, InstanceError> {
    let abs = |v: std::ffi::OsString| Some(PathBuf::from(v)).filter(|p| p.is_absolute());
    if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR").and_then(abs) {
        return Ok(run);
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").and_then(abs) {
        return Ok(data);
    }
    std::env::var_os("HOME")
        .and_then(abs)
        .map(|h| h.join(".local").join("share"))
        .ok_or(InstanceError::NoDir)
}

/// Creates `dir` with mode 0700 when missing, then refuses it unless it is
/// a real directory (not a link) owned by this user with no group or other
/// access.
fn private_dir(dir: &Path) -> Result<(), InstanceError> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    let private =
        meta.file_type().is_dir() && meta.uid() == effective_uid() && meta.mode() & 0o077 == 0;
    if private {
        Ok(())
    } else {
        Err(InstanceError::InsecureDir)
    }
}

fn effective_uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The open, `flock`ed lock file. The kernel drops the lock when the
/// process ends.
#[derive(Debug)]
pub(super) struct Lock {
    _file: File,
    _data: Option<File>,
}

impl Lock {
    pub(super) fn try_acquire(paths: &Paths) -> Result<Option<Self>, InstanceError> {
        let Some(file) = lock_file(&paths.lock)? else {
            return Ok(None);
        };
        let data = match paths.data.as_deref().map(lock_data) {
            None => None,
            Some(Ok(Some(data))) => Some(data),
            // An instance that was started with another runtime directory.
            Some(Ok(None)) => return Ok(None),
            // A folder that takes no lock keeps nobody from starting.
            Some(Err(e)) => {
                tracing::debug!(error = %e, "the data folder is not locked");
                None
            }
        };
        Ok(Some(Self {
            _file: file,
            _data: data,
        }))
    }
}

/// The lock in the data folder `dir`, which is made when missing.
fn lock_data(dir: &Path) -> io::Result<Option<File>> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    lock_file(&dir.join("data.lock"))
}

/// Opens and locks `path`; `None` while another process has it locked.
fn lock_file(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    // SAFETY: the descriptor is valid for the lifetime of `file`, which
    // outlives this call; flock only reads it.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Ok(Some(file));
    }
    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
        Ok(None)
    } else {
        Err(err)
    }
}

pub(super) struct Listener(UnixListener);

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Listener")
    }
}

impl Listener {
    /// Binds the socket; only the lock holder calls this, so removing a
    /// stale file first cannot race another primary.
    pub(super) fn bind(paths: &Paths, _lock: &Lock) -> Result<Self, InstanceError> {
        match std::fs::remove_file(&paths.socket) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let listener = UnixListener::bind(&paths.socket)?;
        // A socket cannot be opened, so `perms::restrict_to_owner` does not
        // apply; the path is in this user's private directory.
        std::fs::set_permissions(&paths.socket, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self(listener))
    }

    /// The next connection from a process of this user; others are closed.
    pub(super) async fn accept(&mut self) -> io::Result<UnixStream> {
        loop {
            let (stream, _) = self.0.accept().await?;
            if same_user(&stream) {
                return Ok(stream);
            }
        }
    }
}

fn same_user(stream: &UnixStream) -> bool {
    stream.peer_cred().is_ok_and(|c| c.uid() == effective_uid())
}

pub(super) async fn connect(paths: &Paths) -> Result<UnixStream, InstanceError> {
    let stream = UnixStream::connect(&paths.socket).await?;
    if same_user(&stream) {
        Ok(stream)
    } else {
        Err(InstanceError::PeerMismatch)
    }
}
