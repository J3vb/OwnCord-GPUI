//! The warm-start file of one account (section 11.1, O-08, D-194):
//! `<data>/accounts/<server-key-hash>/<userId>/snapshot.json`.
//!
//! The session hands it a [`WarmStart`] at most every 30 s and when it ends;
//! each save runs on the blocking pool and a later save wins over an older
//! one still waiting. Sign-out and forget [`WarmFile::close`] it before the
//! account folders go, so no save can bring the file back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use owncord_core::connection::BoxFuture;
use owncord_core::{WarmSink, WarmStart};
use owncord_persist::{AppPaths, SnapshotFile, server_key_hash, write_atomic};
use owncord_proto::UserId;

/// One account's warm-start file.
#[derive(Clone)]
pub struct WarmFile {
    inner: Arc<Inner>,
}

struct Inner {
    dir: PathBuf,
    gate: Mutex<Gate>,
    /// Number of the last save handed in.
    issued: AtomicU64,
}

#[derive(Default)]
struct Gate {
    closed: bool,
    /// Number of the newest save on disk.
    written: u64,
}

impl std::fmt::Debug for WarmFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WarmFile").finish_non_exhaustive()
    }
}

impl WarmFile {
    /// The file of `user` at the server `server_key`, and the account's
    /// folders (data, cache) that sign-out and forget remove. `None` when
    /// the user id cannot name a folder.
    #[must_use]
    pub fn for_account(
        paths: &AppPaths,
        server_key: &str,
        user: UserId,
    ) -> Option<(Self, Vec<PathBuf>)> {
        let [data, cache] = paths.account_dirs(&server_key_hash(server_key), user.get())?;
        let file = Self {
            inner: Arc::new(Inner {
                dir: data.clone(),
                gate: Mutex::new(Gate::default()),
                issued: AtomicU64::new(0),
            }),
        };
        Some((file, vec![data, cache]))
    }

    /// The saved warm start, if one is there and has channels. A corrupt
    /// or newer file is set aside. Blocking.
    #[must_use]
    pub fn load(&self) -> Option<WarmStart> {
        let gate = self.gate();
        if gate.closed {
            return None;
        }
        SnapshotFile::load_or_set_aside(&self.inner.dir)
            .map(|f| WarmStart::from_file(&f))
            .filter(|w| !w.channels.is_empty())
    }

    /// Ends saving: waits for a save already writing, and refuses every
    /// later one. Blocking.
    pub fn close(&self) {
        self.gate().closed = true;
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.inner
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes save number `seq` unless a newer one is on disk or the file
    /// is closed. The gate is held throughout, so [`Self::close`] waits
    /// for it. Blocking.
    fn write(&self, seq: u64, warm: &WarmStart) {
        let mut gate = self.gate();
        if gate.closed || seq <= gate.written {
            return;
        }
        let dir = &self.inner.dir;
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| owncord_platform::restrict_to_owner(dir))
            .map_err(|e| e.to_string())
            .and_then(|()| warm.to_file().encode().map_err(|e| e.to_string()))
            .and_then(|bytes| {
                write_atomic(&SnapshotFile::path_in(dir), &bytes).map_err(|e| e.to_string())
            });
        match written {
            Ok(()) => gate.written = seq,
            Err(error) => tracing::debug!(%error, "the warm-start snapshot was not saved"),
        }
    }
}

impl WarmSink for WarmFile {
    fn save(&self, warm: WarmStart) -> BoxFuture<'static, ()> {
        let seq = self.inner.issued.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        Box::pin(async move {
            let _ = tokio::task::spawn_blocking(move || this.write(seq, &warm)).await;
        })
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Arc;

    use owncord_core::ChannelRow;
    use owncord_proto::ChannelId;
    use owncord_proto::payloads::ChannelKind;

    use super::*;

    /// A scratch folder under the OS temp directory, removed on drop
    /// (`tempfile` is owncord-persist's alone, check-deps).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("oc-warm-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn warm(name: &str) -> WarmStart {
        WarmStart {
            channels: vec![ChannelRow {
                id: ChannelId::new(5).unwrap(),
                name: Arc::from(name),
                kind: ChannelKind::Text,
                category_id: None,
                category: None,
                category_position: 0,
                position: 0,
                topic: None,
                can_send: None,
                can_delete_others: None,
                can_pin: None,
                can_react: None,
                nsfw: false,
                private: false,
                nsfw_acknowledged: false,
            }],
            unread: Vec::new(),
            last_channel: ChannelId::new(5),
        }
    }

    fn file(scratch: &Scratch) -> (WarmFile, Vec<PathBuf>) {
        let paths = AppPaths::from_root(&scratch.0);
        WarmFile::for_account(&paths, "chat.example.org", UserId::new(7).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn a_save_is_read_back_by_the_next_session_owner_only() {
        let scratch = Scratch::new("round");
        let (f, dirs) = file(&scratch);
        assert_eq!(f.load(), None);
        f.save(warm("general")).await;
        let (again, _) = file(&scratch);
        assert_eq!(again.load(), Some(warm("general")));
        assert!(owncord_platform::is_owner_only(&dirs[0]).unwrap());
        assert!(owncord_platform::is_owner_only(&SnapshotFile::path_in(&dirs[0])).unwrap());
        // The path names a hash, never the host.
        assert!(!dirs[0].to_string_lossy().contains("example"));
    }

    #[tokio::test]
    async fn an_older_save_that_runs_late_does_not_replace_a_newer_one() {
        let scratch = Scratch::new("order");
        let (f, _) = file(&scratch);
        let old = f.save(warm("old"));
        let new = f.save(warm("new"));
        new.await;
        old.await;
        assert_eq!(f.load(), Some(warm("new")));
    }

    #[tokio::test]
    async fn no_save_lands_after_close() {
        let scratch = Scratch::new("close");
        let (f, dirs) = file(&scratch);
        let late = f.save(warm("late"));
        f.close();
        late.await;
        assert!(!dirs[0].exists());
        assert_eq!(f.load(), None);
    }
}
