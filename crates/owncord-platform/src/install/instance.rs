//! Single instance (DL-3, DL-4, D-41; design note
//! `docs/architecture/platform.md` section 2).
//!
//! [`start`] runs first in `main`, before logging, the runtime or the
//! window. It either takes the process-lifetime lock and returns
//! [`Startup::Primary`], or hands the launch to the running instance over a
//! local, per-user channel and returns [`Startup::Forwarded`]. The primary
//! then serves later launches with [`InstanceLock::serve`].
//!
//! The lock and the channel are separate: the lock is a `flock` (Linux) or a
//! named mutex (Windows) held until the process exits, so the channel's
//! listener ending (at shutdown, or on an error) never lets a second full
//! instance start. A third lock is on the data folder (`data.rs`), for
//! launches that look for the instance in different places.

#[cfg(target_os = "ios")]
mod alone;
mod data;
mod frame;
#[cfg(all(unix, not(target_os = "ios")))]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "ios")]
use alone as os;
#[cfg(all(unix, not(target_os = "ios")))]
use unix as os;
#[cfg(windows)]
use windows as os;

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

pub use frame::{
    FrameError, InstanceRequest, Launch, MAX_FRAME, MAX_TOKEN, Reply, launch_from_args,
    started_at_login,
};

#[cfg(target_os = "linux")]
pub(crate) use frame::valid_token;

/// The instance name: the app id (section 13).
pub const INSTANCE_NAME: &str = "com.owncord.native";

/// Connections the primary serves at once; more are closed at once.
pub const MAX_CONNECTIONS: usize = 4;

/// Deadline for one connection on the primary side.
pub const CONNECTION_DEADLINE: Duration = Duration::from_secs(2);
/// Pause between a second launch's attempts, and the first accept back-off.
const RETRY: Duration = Duration::from_millis(100);
/// Longest pause after repeated accept failures.
const MAX_BACKOFF: Duration = Duration::from_secs(1);

/// Where and how long to look for the running instance.
#[derive(Debug, Clone)]
pub struct InstanceOptions {
    /// The instance name (lock, socket and pipe names derive from it).
    pub name: String,
    /// Unix only: the directory for the lock and the socket. `None` picks
    /// the user's runtime directory.
    pub dir: Option<std::path::PathBuf>,
    /// The folder of the app's files, which only one process may use,
    /// whatever its instance lock says. `None` leaves that unchecked.
    pub data: Option<std::path::PathBuf>,
    /// How long a second launch keeps trying while the lock is held and a
    /// connected primary does not answer.
    pub connect_wait: Duration,
    /// How long a second launch waits for the reply.
    pub reply_wait: Duration,
    /// How long a second launch waits for the lock of a primary that
    /// answers "shutting down" or is not listening.
    pub shutdown_wait: Duration,
}

impl Default for InstanceOptions {
    fn default() -> Self {
        Self {
            name: INSTANCE_NAME.to_owned(),
            dir: None,
            data: None,
            connect_wait: Duration::from_secs(2),
            reply_wait: Duration::from_secs(2),
            shutdown_wait: Duration::from_secs(6),
        }
    }
}

/// Why single-instance start-up failed. Carries no request data.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InstanceError {
    /// An OS call failed.
    #[error("single-instance I/O failed: {0}")]
    Io(#[from] io::Error),
    /// The instance directory is not a private directory of this user.
    #[error("the instance directory is not private to this user")]
    InsecureDir,
    /// No directory for the instance files could be found.
    #[error("no runtime or data directory for the instance files")]
    NoDir,
    /// The process at the other end belongs to another user.
    #[error("the running instance belongs to another user")]
    PeerMismatch,
    /// The running instance did not answer in time.
    #[error("the running instance did not answer")]
    NoAnswer,
    /// The running instance kept quitting past the wait.
    #[error("the running instance did not finish quitting")]
    StillQuitting,
    /// The request could not be encoded.
    #[error("the launch request is malformed: {0}")]
    Frame(#[from] FrameError),
}

/// How start-up went.
#[derive(Debug)]
pub enum Startup {
    /// This process is the instance: keep the lock until the process exits
    /// and call [`InstanceLock::serve`] once the runtime runs.
    Primary(InstanceLock),
    /// The running instance answered; this process should exit.
    Forwarded(Reply),
}

/// The process-lifetime lock of the primary.
#[derive(Debug)]
pub struct InstanceLock {
    lock: os::Lock,
    _data: Option<std::fs::File>,
    options: InstanceOptions,
}

impl InstanceLock {
    /// Takes both locks; `None` while another process has one of them.
    fn try_acquire(
        paths: &os::Paths,
        options: &InstanceOptions,
    ) -> Result<Option<Self>, InstanceError> {
        let Some(lock) = os::Lock::try_acquire(paths)? else {
            return Ok(None);
        };
        let data = match options.data.as_deref().map(data::take) {
            Some(data::DataFolder::Taken) => return Ok(None),
            Some(data::DataFolder::Free(file)) => file,
            None => None,
        };
        Ok(Some(Self {
            lock,
            _data: data,
            options: options.clone(),
        }))
    }
}

/// Called for each valid request, on a runtime worker. Must not block: it
/// queues the request for the app and says whether that worked.
pub type RequestHandler = Arc<dyn Fn(InstanceRequest) -> Reply + Send + Sync>;

/// The primary's listener. Dropping it stops serving (the lock stays).
#[derive(Debug)]
pub struct InstanceServer {
    shutting_down: Arc<AtomicBool>,
    task: tokio::task::JoinHandle<()>,
}

impl InstanceServer {
    /// From now on every request is answered [`Reply::ShuttingDown`]
    /// without reaching the handler, so a new launch waits for this
    /// process to end and then starts.
    pub fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
    }

    /// A handle that calls [`Self::begin_shutdown`] from anywhere, for the
    /// app's quit sequence.
    pub fn shutdown_switch(&self) -> ShutdownSwitch {
        ShutdownSwitch(Arc::clone(&self.shutting_down))
    }
}

/// Switches an [`InstanceServer`] to answering [`Reply::ShuttingDown`].
#[derive(Debug, Clone)]
pub struct ShutdownSwitch(Arc<AtomicBool>);

impl ShutdownSwitch {
    /// See [`InstanceServer::begin_shutdown`].
    pub fn begin_shutdown(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Drop for InstanceServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Takes the instance lock, or forwards `request` to the running instance
/// (design note section 2). Synchronous: call it first in `main`.
///
/// # Errors
///
/// When the lock or the channel cannot be set up, the running instance
/// belongs to another user, does not answer, or keeps quitting.
pub fn start(
    options: InstanceOptions,
    request: &InstanceRequest,
) -> Result<Startup, InstanceError> {
    let payload = request.encode()?;
    let paths = os::Paths::new(&options)?;
    if let Some(lock) = InstanceLock::try_acquire(&paths, &options)? {
        return Ok(Startup::Primary(lock));
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    #[expect(
        clippy::disallowed_methods,
        reason = "D-41: runs in main before any runtime or window exists; a second launch only waits for the primary's answer"
    )]
    let started = rt.block_on(second_launch(&paths, &options, &payload));
    started
}

/// Forwards the request until the running instance answers, or takes the
/// lock once it is free. A primary that is quitting (reply 2), has just
/// stopped listening, or died mid-exchange frees the lock soon after, so
/// every failed exchange tries the lock before it tries again; a reply from
/// whichever process holds the lock now ends the wait.
async fn second_launch(
    paths: &os::Paths,
    options: &InstanceOptions,
    payload: &[u8],
) -> Result<Startup, InstanceError> {
    let start = tokio::time::Instant::now();
    let mut deadline = start + options.connect_wait;
    let mut quitting = false;
    loop {
        match forward_once(paths, options, payload).await {
            Ok(Reply::ShuttingDown) => {
                quitting = true;
                deadline = deadline.max(start + options.shutdown_wait);
            }
            Ok(reply) => return Ok(Startup::Forwarded(reply)),
            // No listener while the lock is held (refused, or closed
            // mid-exchange): the primary is still binding, or has stopped
            // serving near the end of its quit and frees the lock soon.
            Err(InstanceError::Io(_)) => deadline = deadline.max(start + options.shutdown_wait),
            // Connected but silent: a hung primary gets only `connect_wait`.
            Err(InstanceError::NoAnswer) => {}
            Err(e) => return Err(e),
        }
        if let Some(lock) = InstanceLock::try_acquire(paths, options)? {
            return Ok(Startup::Primary(lock));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(if quitting {
                InstanceError::StillQuitting
            } else {
                InstanceError::NoAnswer
            });
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// One connection: send the request, read the one-byte reply.
async fn forward_once(
    paths: &os::Paths,
    options: &InstanceOptions,
    payload: &[u8],
) -> Result<Reply, InstanceError> {
    let exchange = async {
        let mut conn = os::connect(paths).await?;
        let len = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge)?;
        conn.write_all(&len.to_le_bytes()).await?;
        conn.write_all(payload).await?;
        conn.flush().await?;
        let mut byte = [0_u8; 1];
        conn.read_exact(&mut byte).await?;
        Reply::from_byte(byte[0]).ok_or(InstanceError::NoAnswer)
    };
    tokio::time::timeout(options.reply_wait, exchange)
        .await
        .map_err(|_| InstanceError::NoAnswer)?
}

impl InstanceLock {
    /// Starts serving later launches on the current tokio runtime. Keep the
    /// returned server for as long as launches should reach `handler`.
    ///
    /// # Errors
    ///
    /// When the channel cannot be bound.
    pub fn serve(&self, handler: RequestHandler) -> Result<InstanceServer, InstanceError> {
        let paths = os::Paths::new(&self.options)?;
        let listener = os::Listener::bind(&paths, &self.lock)?;
        let shutting_down = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&shutting_down);
        let task = tokio::spawn(accept_loop(listener, flag, handler));
        Ok(InstanceServer {
            shutting_down,
            task,
        })
    }
}

async fn accept_loop(mut listener: os::Listener, flag: Arc<AtomicBool>, handler: RequestHandler) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut handlers = JoinSet::new();
    let mut backoff = RETRY;
    loop {
        while handlers.try_join_next().is_some() {}
        let conn = match listener.accept().await {
            Ok(c) => {
                backoff = RETRY;
                c
            }
            Err(e) => {
                // Out of descriptors or pipe instances: wait for handlers
                // to finish rather than stop serving for good.
                if backoff == MAX_BACKOFF {
                    tracing::debug!(error = %e, "single-instance accept still failing");
                } else {
                    tracing::warn!(error = %e, "single-instance accept failed; retrying");
                }
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let Ok(slot) = Arc::clone(&slots).try_acquire_owned() else {
            continue;
        };
        let (flag, handler) = (Arc::clone(&flag), Arc::clone(&handler));
        handlers.spawn(async move {
            let _slot = slot;
            let served =
                tokio::time::timeout(CONNECTION_DEADLINE, serve_one(conn, &flag, &handler));
            if let Ok(Err(e)) = served.await {
                tracing::debug!(error = %e, "single-instance request refused");
            }
        });
    }
}

async fn serve_one<C>(mut conn: C, flag: &AtomicBool, handler: &RequestHandler) -> io::Result<()>
where
    C: AsyncRead + AsyncWrite + Unpin,
{
    let mut len = [0_u8; 4];
    conn.read_exact(&mut len).await?;
    let len = usize::try_from(u32::from_le_bytes(len)).unwrap_or(usize::MAX);
    if len > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0_u8; len];
    conn.read_exact(&mut payload).await?;
    let request = InstanceRequest::decode(&payload)
        .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
    let reply = if flag.load(Ordering::SeqCst) {
        Reply::ShuttingDown
    } else {
        handler(request)
    };
    conn.write_all(&[reply.to_byte()]).await?;
    conn.flush().await
}

#[cfg(test)]
mod tests;
