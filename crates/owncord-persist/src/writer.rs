//! The persist writer task (section 11.2): one task owns every write, takes
//! requests from a bounded queue, keeps only the newest bytes per file, and
//! ends on its own [`WriterHandle::stop`] message after flushing, so shutdown
//! never loses a write that was queued before it.
//!
//! A failed write keeps its bytes and is retried with exponential backoff
//! (and on every later batch) until it succeeds or a newer write for the
//! same file replaces it; every flush reports a file that is still failing,
//! and [`WriterHandle::unsaved`] says whether any is.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};

use crate::atomic::write_atomic;
use crate::error::{PersistError, file_name};

/// Requests the writer queue holds before senders wait.
pub const WRITER_QUEUE_CAPACITY: usize = 64;

/// Files whose failed bytes are kept for retry; past this, a failure is
/// reported once and its bytes dropped, and [`WriterHandle::unsaved`] no
/// longer counts it. The app saves far fewer files than this.
const MAX_RETRY_FILES: usize = 256;

/// First retry delay after a failed write; doubles up to [`RETRY_MAX`].
const RETRY_FIRST: Duration = Duration::from_millis(250);

/// Longest retry delay.
const RETRY_MAX: Duration = Duration::from_secs(30);

/// Failure of a writer request.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriterError {
    /// The writer has stopped; the request was not carried out.
    #[error("persist writer stopped")]
    Closed,
    /// A write is failing: [`PersistError::WriteFailing`] while its bytes
    /// are kept for retry, or the error itself when they had to be dropped.
    #[error(transparent)]
    Write(#[from] PersistError),
}

enum Command {
    Write { path: PathBuf, bytes: Vec<u8> },
    Flush(oneshot::Sender<Result<(), PersistError>>),
    Stop(oneshot::Sender<Result<(), PersistError>>),
}

/// Sends requests to the writer task. Cheap to clone.
#[derive(Debug, Clone)]
pub struct WriterHandle {
    tx: mpsc::Sender<Command>,
    unsaved: watch::Receiver<bool>,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Write { path, bytes } => f
                .debug_struct("Write")
                .field("file", &file_name(path))
                .field("len", &bytes.len())
                .finish(),
            Self::Flush(_) => f.write_str("Flush"),
            Self::Stop(_) => f.write_str("Stop"),
        }
    }
}

/// Starts the writer task.
#[derive(Debug)]
pub struct PersistWriter;

impl PersistWriter {
    /// Spawns the writer on the current tokio runtime. Writes run on the
    /// blocking pool.
    #[must_use]
    pub fn spawn() -> (WriterHandle, tokio::task::JoinHandle<()>) {
        let (tx, rx) = mpsc::channel(WRITER_QUEUE_CAPACITY);
        let (failing, unsaved) = watch::channel(false);
        let task = tokio::spawn(run(rx, failing));
        (WriterHandle { tx, unsaved }, task)
    }
}

impl WriterHandle {
    /// `true` while a file waits to be written again after a failure.
    #[must_use]
    pub fn unsaved(&self) -> watch::Receiver<bool> {
        self.unsaved.clone()
    }

    /// Queues `bytes` to replace `path` atomically. A later write to the
    /// same path that is still queued replaces this one. Waits while the
    /// queue is full.
    ///
    /// # Errors
    ///
    /// [`WriterError::Closed`] after the writer stopped.
    pub async fn write(&self, path: PathBuf, bytes: Vec<u8>) -> Result<(), WriterError> {
        self.tx
            .send(Command::Write { path, bytes })
            .await
            .map_err(|_| WriterError::Closed)
    }

    /// Waits until every write queued before this call is on disk.
    ///
    /// # Errors
    ///
    /// [`WriterError::Write`] with the first write failure since the last
    /// flush, or [`WriterError::Closed`].
    pub async fn flush(&self) -> Result<(), WriterError> {
        let (reply, done) = oneshot::channel();
        self.tx
            .send(Command::Flush(reply))
            .await
            .map_err(|_| WriterError::Closed)?;
        done.await
            .map_err(|_| WriterError::Closed)?
            .map_err(WriterError::Write)
    }

    /// Writes everything queued before this call, then ends the task.
    /// Requests sent after it fail with [`WriterError::Closed`].
    ///
    /// # Errors
    ///
    /// As [`WriterHandle::flush`].
    pub async fn stop(&self) -> Result<(), WriterError> {
        let (reply, done) = oneshot::channel();
        self.tx
            .send(Command::Stop(reply))
            .await
            .map_err(|_| WriterError::Closed)?;
        done.await
            .map_err(|_| WriterError::Closed)?
            .map_err(WriterError::Write)
    }
}

/// Bytes of a failed write, kept for retry.
struct Failed {
    bytes: Vec<u8>,
    attempts: u32,
}

enum Wake {
    Command(Command),
    RetryDue,
    Closed,
}

async fn run(mut rx: mpsc::Receiver<Command>, failing: watch::Sender<bool>) {
    let mut retry: BTreeMap<PathBuf, Failed> = BTreeMap::new();
    let mut lost: Vec<PersistError> = Vec::new();
    let mut backoff = RETRY_FIRST;
    loop {
        let wake = if retry.is_empty() {
            rx.recv().await.map_or(Wake::Closed, Wake::Command)
        } else {
            match tokio::time::timeout(backoff, rx.recv()).await {
                Ok(Some(cmd)) => Wake::Command(cmd),
                Ok(None) => Wake::Closed,
                Err(_) => Wake::RetryDue,
            }
        };

        // Retries first; a newer write for the same file replaces them.
        let mut pending: BTreeMap<PathBuf, (Vec<u8>, u32)> = std::mem::take(&mut retry)
            .into_iter()
            .map(|(path, f)| (path, (f.bytes, f.attempts)))
            .collect();
        let mut waiters = Vec::new();
        let mut stop = None;
        let mut closed = false;
        let mut next = match wake {
            Wake::Command(cmd) => Some(cmd),
            Wake::RetryDue => None,
            Wake::Closed => {
                closed = true;
                None
            }
        };
        while let Some(cmd) = next.take() {
            match cmd {
                Command::Write { path, bytes } => {
                    pending.insert(path, (bytes, 0));
                }
                Command::Flush(reply) => waiters.push(reply),
                Command::Stop(reply) => {
                    // Requests sent after Stop fail with Closed.
                    rx.close();
                    stop = Some(reply);
                    break;
                }
            }
            next = rx.try_recv().ok();
        }

        let mut failed_now = false;
        for (path, (bytes, attempts)) in pending {
            let (target, data) = (path.clone(), bytes.clone());
            let outcome = tokio::task::spawn_blocking(move || write_atomic(&target, &data)).await;
            let error = match outcome {
                Ok(Ok(())) => continue,
                Ok(Err(e)) => e,
                Err(_) => PersistError::Io {
                    file: file_name(&path),
                    source: std::io::Error::other("write task failed"),
                },
            };
            failed_now = true;
            if attempts == 0 {
                tracing::warn!(error = %error, "a saved file could not be written");
            }
            if retry.len() < MAX_RETRY_FILES {
                let attempts = attempts.saturating_add(1);
                retry.insert(path, Failed { bytes, attempts });
            } else if lost.len() < MAX_RETRY_FILES {
                lost.push(error);
            }
        }
        backoff = if failed_now {
            backoff.saturating_mul(2).min(RETRY_MAX)
        } else if retry.is_empty() {
            RETRY_FIRST
        } else {
            backoff
        };

        failing
            .send_if_modified(|now| std::mem::replace(now, !retry.is_empty()) == retry.is_empty());

        for reply in waiters {
            let _ = reply.send(status(&retry, &mut lost));
        }
        if let Some(reply) = stop {
            let _ = reply.send(status(&retry, &mut lost));
            return;
        }
        if closed {
            return;
        }
    }
}

/// The result a flush or stop reports: a file still failing, else a dropped
/// failure, else success.
fn status(
    retry: &BTreeMap<PathBuf, Failed>,
    lost: &mut Vec<PersistError>,
) -> Result<(), PersistError> {
    if let Some((path, failed)) = retry.iter().next() {
        return Err(PersistError::WriteFailing {
            file: file_name(path),
            attempts: failed.attempts,
        });
    }
    if lost.is_empty() {
        Ok(())
    } else {
        Err(lost.remove(0))
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queued_writes_coalesce_and_stop_flushes_them() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let (handle, task) = PersistWriter::spawn();
        for i in 0..10u8 {
            handle.write(file.clone(), vec![b'0' + i]).await.unwrap();
        }
        handle.stop().await.unwrap();
        task.await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"9");
        assert!(matches!(
            handle.write(file.clone(), b"late".to_vec()).await,
            Err(WriterError::Closed)
        ));
        assert!(matches!(handle.flush().await, Err(WriterError::Closed)));
    }

    #[tokio::test]
    async fn failed_write_is_kept_and_retried_until_it_lands() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let good = dir.path().join("other.json");
        // A directory at the target makes the rename fail.
        std::fs::create_dir(&file).unwrap();
        let (handle, _task) = PersistWriter::spawn();
        handle.write(file.clone(), b"v1".to_vec()).await.unwrap();
        handle.write(good.clone(), b"ok".to_vec()).await.unwrap();
        let unsaved = handle.unsaved();
        let first = handle.flush().await;
        assert!(*unsaved.borrow());
        assert!(matches!(
            first,
            Err(WriterError::Write(PersistError::WriteFailing {
                attempts: 1,
                ..
            }))
        ));
        assert_eq!(std::fs::read(&good).unwrap(), b"ok");
        // A newer write replaces the kept bytes; still failing.
        handle.write(file.clone(), b"v2".to_vec()).await.unwrap();
        assert!(handle.flush().await.is_err());

        std::fs::remove_dir(&file).unwrap();
        // The backoff timer retries without any new request.
        for _ in 0..400 {
            if std::fs::read(&file).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"v2");
        handle.flush().await.unwrap();
        assert!(!*unsaved.borrow());
        handle.stop().await.unwrap();
    }

    #[tokio::test]
    async fn flush_retries_a_failed_write_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pins.json");
        std::fs::create_dir(&file).unwrap();
        let (handle, _task) = PersistWriter::spawn();
        handle.write(file.clone(), b"new".to_vec()).await.unwrap();
        assert!(handle.flush().await.is_err());
        std::fs::remove_dir(&file).unwrap();
        handle.flush().await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        handle.stop().await.unwrap();
    }
}
