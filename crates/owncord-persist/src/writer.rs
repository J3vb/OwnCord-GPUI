//! The persist writer task (section 11.2): one task owns every write, takes
//! requests from a bounded queue, keeps only the newest bytes per file, and
//! ends on its own [`WriterHandle::stop`] message after flushing, so shutdown
//! never loses a write that was queued before it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use tokio::sync::{mpsc, oneshot};

use crate::atomic::write_atomic;
use crate::error::{PersistError, file_name};

/// Requests the writer queue holds before senders wait.
pub const WRITER_QUEUE_CAPACITY: usize = 64;

/// Write failures kept for the next flush.
const MAX_KEPT_FAILURES: usize = 16;

/// Failure of a writer request.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WriterError {
    /// The writer has stopped; the request was not carried out.
    #[error("persist writer stopped")]
    Closed,
    /// A write failed (reported once, to the next flush or stop).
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
        let task = tokio::spawn(run(rx));
        (WriterHandle { tx }, task)
    }
}

impl WriterHandle {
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

async fn run(mut rx: mpsc::Receiver<Command>) {
    let mut failures: Vec<PersistError> = Vec::new();
    while let Some(first) = rx.recv().await {
        let mut pending: BTreeMap<PathBuf, Vec<u8>> = BTreeMap::new();
        let mut waiters = Vec::new();
        let mut stop = None;
        let mut next = Some(first);
        while let Some(cmd) = next.take() {
            match cmd {
                Command::Write { path, bytes } => {
                    pending.insert(path, bytes);
                }
                Command::Flush(reply) => waiters.push(reply),
                Command::Stop(reply) => {
                    stop = Some(reply);
                    break;
                }
            }
            next = rx.try_recv().ok();
        }

        for (path, bytes) in pending {
            let name = file_name(&path);
            let outcome = tokio::task::spawn_blocking(move || write_atomic(&path, &bytes)).await;
            let failure = match outcome {
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e),
                Err(_) => Some(PersistError::Io {
                    file: name,
                    source: std::io::Error::other("write task failed"),
                }),
            };
            if let Some(e) = failure
                && failures.len() < MAX_KEPT_FAILURES
            {
                failures.push(e);
            }
        }

        for reply in waiters {
            let result = if failures.is_empty() {
                Ok(())
            } else {
                Err(failures.remove(0))
            };
            let _ = reply.send(result);
        }
        if let Some(reply) = stop {
            let result = if failures.is_empty() {
                Ok(())
            } else {
                Err(failures.remove(0))
            };
            let _ = reply.send(result);
            return;
        }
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
    async fn failed_write_is_reported_to_flush_once() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("missing-dir").join("x.json");
        let good = dir.path().join("y.json");
        let (handle, _task) = PersistWriter::spawn();
        handle.write(bad, b"1".to_vec()).await.unwrap();
        handle.write(good.clone(), b"2".to_vec()).await.unwrap();
        assert!(matches!(
            handle.flush().await,
            Err(WriterError::Write(PersistError::Io { .. }))
        ));
        assert_eq!(std::fs::read(&good).unwrap(), b"2");
        handle.flush().await.unwrap();
        handle.stop().await.unwrap();
    }
}
