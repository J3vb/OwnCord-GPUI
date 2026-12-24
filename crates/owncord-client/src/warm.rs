//! The warm-start file of one account (section 11.1, O-08, D-194):
//! `<data>/accounts/<server-key-hash>/<userId>/snapshot.json`.
//!
//! The session hands it a [`WarmStart`] at most every 30 s and when it ends;
//! each save runs on the blocking pool and a later save wins over an older
//! one still waiting. Sign-out and forget [`WarmFile::close`] it before the
//! account folders go, so no save can bring the file back. [`WarmFiles`]
//! hands every sign-in of one account the same open file, so a sign-in
//! reads only after the last session's save, and forget closes the file of
//! a sign-in still starting.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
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

    /// Runs `f` on the account folder while the folder is open; `None` once
    /// [`Self::close`] ran. The gate is held throughout, so close waits for
    /// `f`. Blocking.
    pub(crate) fn while_open<R>(&self, f: impl FnOnce(&Path) -> R) -> Option<R> {
        let gate = self.gate();
        (!gate.closed).then(|| f(&self.inner.dir))
    }

    /// Ends saving: waits for a save already writing, and refuses every
    /// later one. Blocking.
    pub fn close(&self) {
        self.gate().closed = true;
    }

    /// Whether [`Self::close`] ran. Blocking (waits for a running save).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.gate().closed
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.inner
            .gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes save number `seq` unless a newer one is on disk or the file
    /// is closed. The gate is held throughout, so [`Self::close`] waits
    /// for it. `false` only when the write failed. Blocking.
    fn write(&self, seq: u64, warm: &WarmStart) -> bool {
        let mut gate = self.gate();
        if gate.closed || seq <= gate.written {
            return true;
        }
        let dir = &self.inner.dir;
        let written = prepare_dir(dir)
            .and_then(|()| warm.to_file().encode().map_err(|e| e.to_string()))
            .and_then(|bytes| {
                write_atomic(&SnapshotFile::path_in(dir), &bytes).map_err(|e| e.to_string())
            });
        match written {
            Ok(()) => {
                gate.written = seq;
                true
            }
            Err(error) => {
                tracing::debug!(%error, "the warm-start snapshot was not saved");
                false
            }
        }
    }
}

/// Creates the account folder `dir`, owner-only. Blocking.
pub(crate) fn prepare_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .and_then(|()| owncord_platform::restrict_to_owner(dir))
        .map_err(|e| e.to_string())
}

/// The open warm-start files, one per account folder.
#[derive(Debug, Clone, Default)]
pub struct WarmFiles {
    open: Arc<Mutex<BTreeMap<PathBuf, WarmFile>>>,
}

impl WarmFiles {
    /// The open file of an account (a closed one is replaced) and its
    /// folders. Blocking (a closed check waits for a running save).
    #[must_use]
    pub fn open(
        &self,
        paths: &AppPaths,
        server_key: &str,
        user: UserId,
    ) -> Option<(WarmFile, Vec<PathBuf>)> {
        let (fresh, dirs) = WarmFile::for_account(paths, server_key, user)?;
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let key = fresh.inner.dir.clone();
        let file = match open.get(&key) {
            Some(f) if !f.is_closed() => f.clone(),
            _ => {
                open.insert(key, fresh.clone());
                fresh
            }
        };
        Some((file, dirs))
    }

    /// Closes the account's open file, if any, and returns its folders for
    /// removal. Blocking.
    #[must_use]
    pub fn close(&self, paths: &AppPaths, server_key: &str, user: UserId) -> Vec<PathBuf> {
        let Some((fresh, dirs)) = WarmFile::for_account(paths, server_key, user) else {
            return Vec::new();
        };
        let open = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&fresh.inner.dir);
        if let Some(f) = open {
            f.close();
        }
        dirs
    }
}

impl WarmSink for WarmFile {
    fn save(&self, warm: WarmStart) -> BoxFuture<'static, bool> {
        let seq = self.inner.issued.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || this.write(seq, &warm))
                .await
                .unwrap_or(false)
        })
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Arc;

    use owncord_core::ChannelRow;
    use owncord_proto::ChannelId;
    use owncord_proto::payloads::{ChannelKind, NotificationLevel};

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
                can_attach: None,
                can_bypass_slow_mode: None,
                slow_mode: 0,
                text_chat: None,
                can_delete_others: None,
                can_pin: None,
                can_react: None,
                voice: owncord_core::VoiceRules::default(),
                nsfw: false,
                private: false,
                nsfw_acknowledged: false,
                notification_default: NotificationLevel::Unset,
                forum: None,
            }],
            unread: Vec::new(),
            last_channel: ChannelId::new(5),
            idle_chosen: false,
            status_timer: None,
            status_told: None,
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

    /// Edge case: sign-out closes the file while a save holds it; the
    /// close waits for that save, and nothing is written after it.
    #[tokio::test]
    async fn close_waits_for_a_running_save_and_refuses_later_ones() {
        let scratch = Scratch::new("race");
        let (f, dirs) = file(&scratch);
        let held = f.gate();
        let closer = {
            let f = f.clone();
            std::thread::spawn(move || f.close())
        };
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!closer.is_finished(), "close waits for the running save");
        drop(held);
        closer.join().unwrap();
        assert!(f.save(warm("late")).await);
        assert!(!dirs[0].exists());
    }

    /// Two sign-ins of one account share one file; forget closes it, and
    /// the next sign-in gets a fresh one.
    #[tokio::test]
    async fn sign_ins_share_the_file_until_forget_closes_it() {
        let scratch = Scratch::new("shared");
        let paths = AppPaths::from_root(&scratch.0);
        let files = WarmFiles::default();
        let user = UserId::new(7).unwrap();
        let (a, _) = files.open(&paths, "chat.example.org", user).unwrap();
        let (b, _) = files.open(&paths, "chat.example.org", user).unwrap();
        assert!(Arc::ptr_eq(&a.inner, &b.inner));
        let dirs = files.close(&paths, "chat.example.org", user);
        assert_eq!(dirs.len(), 2);
        assert!(a.is_closed());
        let (c, _) = files.open(&paths, "chat.example.org", user).unwrap();
        assert!(!c.is_closed());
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
