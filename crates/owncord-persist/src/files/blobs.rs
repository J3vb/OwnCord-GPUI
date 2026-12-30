//! The size-capped blob cache of one account (section 11 table: image and
//! attachment cache under `<cache>/accounts/<server-key-hash>/<userId>/`).
//!
//! Fetched media bytes are kept as owner-only files named by a key the
//! caller builds from checked parts, written atomically, evicted least
//! recently used first past the byte cap (use order within a run; write
//! order across restarts). The directory is created by the first write, not
//! by opening, so opening a cache never brings back a removed folder. The
//! blobs already there are listed by [`BlobCache::list`] or the first use.
//! Sign-out and forget remove the account's directory;
//! [`BlobCache::close`] first, so no write that was under way can create it
//! again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::atomic::{read_capped, remove_dir_if_present, write_atomic_unsynced};
use crate::error::{PersistError, io_err};
use crate::paths::{AppPaths, ensure_dir};

/// The folder of the blob cache inside an account's cache folder.
pub const BLOBS_DIR: &str = "blobs";

/// The folder beside it, with the files the user opened in another app.
pub const OPENED_DIR: &str = "opened";

/// Default cap of one account's blob cache, in bytes.
pub const DEFAULT_BLOB_CACHE_BYTES: u64 = 256 * 1024 * 1024;

/// Largest blob kept, in bytes.
pub const MAX_BLOB_BYTES: u64 = 16 * 1024 * 1024;

/// Most files listed when opening, so a hostile folder cannot make start-up
/// unbounded.
const MAX_INDEXED: usize = 100_000;

/// Whether `key` may name a blob: 1 to 128 of `[A-Za-z0-9_-]`, not starting
/// with `-` (temp files start with `.`).
pub fn valid_blob_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && !key.starts_with('-')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether `bytes` end as a file does whose last part never reached the disk
/// before a power cut: empty, or filled up with zeros. A few whole pictures
/// end so too; those are fetched once more per run.
fn torn(bytes: &[u8]) -> bool {
    bytes.iter().rev().take(16).all(|b| *b == 0)
}

/// Deletes the blobs in `dir`; other files and links stay. A missing folder
/// is empty. Returns whether every blob went.
fn delete_blobs(dir: &Path) -> bool {
    let list = match std::fs::read_dir(dir) {
        Ok(list) => list,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut all = true;
    for entry in list {
        let Ok(entry) = entry else {
            all = false;
            continue;
        };
        let is_blob = entry.file_type().is_ok_and(|t| t.is_file())
            && valid_blob_key(&entry.file_name().to_string_lossy());
        if is_blob && let Err(e) = std::fs::remove_file(entry.path()) {
            all &= e.kind() == std::io::ErrorKind::NotFound;
        }
    }
    all
}

/// The folders in `dir`, links not followed, and whether it could be read;
/// a missing `dir` has none.
fn folders(dir: &Path) -> (Vec<PathBuf>, bool) {
    match std::fs::read_dir(dir) {
        Ok(list) => (
            list.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path())
                .collect(),
            true,
        ),
        Err(e) => (Vec::new(), e.kind() == std::io::ErrorKind::NotFound),
    }
}

/// Deletes the blobs of every account under `paths`. Clear an open cache
/// with [`BlobCache::clear`] first, so its index is empty too; one that
/// opens meanwhile sees the deleted blobs as missing. Returns whether every
/// blob went.
pub fn clear_blob_folders(paths: &AppPaths) -> bool {
    let (accounts, mut all) = account_folders(paths.cache_dir());
    for account in accounts {
        all &= delete_blobs(&account.join(BLOBS_DIR));
    }
    all
}

/// Deletes the files that were opened in another app, of every account under
/// `paths`. Returns whether all went: an app may still hold one open.
pub fn clear_opened_folders(paths: &AppPaths) -> bool {
    let (accounts, mut all) = account_folders(paths.cache_dir());
    for account in accounts {
        all &= remove_dir_if_present(&account.join(OPENED_DIR)).is_ok();
    }
    all
}

/// The accounts' folders under `root`, the data or the cache folder, and
/// whether all could be listed.
pub(crate) fn account_folders(root: &Path) -> (Vec<PathBuf>, bool) {
    let (servers, mut all) = folders(&root.join("accounts"));
    let mut found = Vec::new();
    for server in servers {
        let (accounts, read) = folders(&server);
        all &= read;
        found.extend(accounts);
    }
    (found, all)
}

#[derive(Debug, Clone, Copy)]
struct Meta {
    size: u64,
    tick: u64,
    /// Written since the cache opened, so not cut off by a power cut.
    fresh: bool,
}

#[derive(Debug, Default)]
struct Index {
    open: bool,
    /// The blobs of earlier runs are in it.
    listed: bool,
    used: u64,
    tick: u64,
    entries: HashMap<String, Meta>,
}

/// What the one writer at a time knows.
#[derive(Debug, Default)]
struct Writing {
    /// The folder was made owner-only since the cache opened.
    restricted: bool,
}

/// One account's blob cache. Methods do blocking file I/O: call them off
/// the async threads.
#[derive(Debug)]
pub struct BlobCache {
    dir: PathBuf,
    cap: u64,
    index: Mutex<Index>,
    /// Held across a write, so reads never wait on the disk and
    /// [`BlobCache::close`] waits for a write under way.
    writing: Mutex<Writing>,
}

/// The blobs in `dir`, oldest first, after deleting temp files a crash left
/// and the oldest blobs past `cap`. A missing folder is empty; it is not
/// created here.
fn list_blobs(dir: &Path, cap: u64) -> Result<Index, PersistError> {
    let mut found: Vec<(String, u64, std::time::SystemTime)> = Vec::new();
    match std::fs::read_dir(dir) {
        Ok(list) => {
            for entry in list.flatten() {
                if found.len() >= MAX_INDEXED {
                    break;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(meta) = entry.metadata() else { continue };
                if !meta.is_file() {
                    continue;
                }
                if name.starts_with('.') && name.ends_with(".tmp") {
                    let _ = std::fs::remove_file(entry.path());
                    continue;
                }
                if !valid_blob_key(&name) {
                    continue;
                }
                let at = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
                found.push((name, meta.len(), at));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(dir)(e)),
    }
    // Newest first: keep what fits, delete the rest in one pass.
    found.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
    let mut kept = Vec::with_capacity(found.len());
    let mut used = 0u64;
    for (name, size, _) in found {
        if used.saturating_add(size) > cap {
            let _ = std::fs::remove_file(dir.join(&name));
        } else {
            used = used.saturating_add(size);
            kept.push((name, size));
        }
    }
    let mut index = Index {
        open: true,
        listed: true,
        used,
        ..Index::default()
    };
    for (name, size) in kept.into_iter().rev() {
        index.tick = index.tick.saturating_add(1);
        let tick = index.tick;
        let fresh = false;
        index.entries.insert(name, Meta { size, tick, fresh });
    }
    Ok(index)
}

impl BlobCache {
    /// Opens the cache in `dir` with a cap of `cap` bytes and lists the
    /// blobs already there.
    ///
    /// # Errors
    ///
    /// As [`BlobCache::list`].
    pub fn open(dir: PathBuf, cap: u64) -> Result<Self, PersistError> {
        let cache = Self::unlisted(dir, cap);
        cache.list()?;
        Ok(cache)
    }

    /// The cache in `dir` without looking at the folder, for a caller that
    /// must not wait: call [`BlobCache::list`] off its thread. A use before
    /// that lists, or waits for the listing under way.
    pub fn unlisted(dir: PathBuf, cap: u64) -> Self {
        Self {
            dir,
            cap: cap.max(1),
            index: Mutex::new(Index {
                open: true,
                ..Index::default()
            }),
            writing: Mutex::default(),
        }
    }

    /// Lists the blobs of earlier runs unless that was done or the cache is
    /// closed. When it fails the cache is closed.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] when the directory exists but cannot be listed.
    pub fn list(&self) -> Result<(), PersistError> {
        self.listed(&mut self.lock_as_is())
    }

    fn listed(&self, index: &mut Index) -> Result<(), PersistError> {
        if index.open && !index.listed {
            // Closed unless the listing says otherwise.
            *index = Index::default();
            *index = list_blobs(&self.dir, self.cap)?;
        }
        Ok(())
    }

    fn lock_as_is(&self) -> MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self) -> MutexGuard<'_, Index> {
        let mut index = self.lock_as_is();
        if let Err(e) = self.listed(&mut index) {
            tracing::warn!(error = %e, "the picture cache was not read: nothing is kept on disk");
        }
        index
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(key)
    }

    /// The blob for `key`, if cached; marks it recently used.
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        if !valid_blob_key(key) {
            return None;
        }
        let (seen, fresh) = {
            let mut index = self.lock();
            if !index.open {
                return None;
            }
            index.tick = index.tick.saturating_add(1);
            let tick = index.tick;
            let meta = index.entries.get_mut(key)?;
            meta.tick = tick;
            (tick, meta.fresh)
        };
        match read_capped(&self.path(key), MAX_BLOB_BYTES) {
            Ok(Some(bytes)) if fresh || !torn(&bytes) => Some(bytes),
            _ => {
                // Dropped only if no newer use or write replaced the entry
                // meanwhile.
                let mut index = self.lock();
                if index.entries.get(key).is_some_and(|m| m.tick == seen)
                    && let Some(m) = index.entries.remove(key)
                {
                    index.used = index.used.saturating_sub(m.size);
                    let _ = std::fs::remove_file(self.path(key));
                }
                None
            }
        }
    }

    /// Stores `bytes` under `key`, then evicts the least recently used
    /// blobs past the cap. A blob over [`MAX_BLOB_BYTES`] or an eighth of
    /// the cap, a bad key or a closed cache stores nothing.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`] or [`PersistError::Permissions`] when the
    /// directory cannot be created, or as [`write_atomic_unsynced`].
    pub fn put(&self, key: &str, bytes: &[u8]) -> Result<(), PersistError> {
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if !valid_blob_key(key) || size > MAX_BLOB_BYTES || size > self.cap / 8 {
            return Ok(());
        }
        let mut writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        if !self.lock().open {
            return Ok(());
        }
        // `close` waits on `writing`, so the folder cannot be removed
        // between this check and the write.
        // Once is enough, and again when the folder had to be made anew.
        writing.restricted &= self.dir.is_dir();
        if !writing.restricted {
            ensure_dir(&self.dir)?;
            writing.restricted = true;
        }
        write_atomic_unsynced(&self.path(key), bytes)?;
        let mut index = self.lock();
        index.tick = index.tick.saturating_add(1);
        let tick = index.tick;
        let fresh = true;
        let meta = Meta { size, tick, fresh };
        if let Some(old) = index.entries.insert(key.to_owned(), meta) {
            index.used = index.used.saturating_sub(old.size);
        }
        index.used = index.used.saturating_add(size);
        self.evict(&mut index);
        Ok(())
    }

    fn evict(&self, index: &mut Index) {
        while index.used > self.cap {
            let Some(oldest) = index
                .entries
                .iter()
                .min_by_key(|(_, m)| m.tick)
                .map(|(k, _)| k.clone())
            else {
                index.used = 0;
                return;
            };
            if let Some(m) = index.entries.remove(&oldest) {
                index.used = index.used.saturating_sub(m.size);
            }
            let _ = std::fs::remove_file(self.path(&oldest));
        }
    }

    /// Drops the blob for `key`, if any.
    pub fn remove(&self, key: &str) {
        if !valid_blob_key(key) {
            return;
        }
        let mut index = self.lock();
        if let Some(m) = index.entries.remove(key) {
            index.used = index.used.saturating_sub(m.size);
        }
        if index.open {
            let _ = std::fs::remove_file(self.path(key));
        }
    }

    /// Deletes every blob; the cache stays open. A write under way finishes
    /// first and its blob goes too. A closed cache deletes nothing: its
    /// folder may be gone or belong to a newer cache. Returns whether every
    /// blob went.
    pub fn clear(&self) -> bool {
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        {
            let mut index = self.lock();
            if !index.open {
                return true;
            }
            index.entries.clear();
            index.used = 0;
        }
        delete_blobs(&self.dir)
    }

    /// Stops all reads and writes; a write under way finishes first. Call
    /// before removing the account's directory.
    pub fn close(&self) {
        {
            let mut index = self.lock_as_is();
            index.open = false;
            index.entries.clear();
            index.used = 0;
        }
        drop(self.writing.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// Bytes held.
    pub fn used(&self) -> u64 {
        self.lock().used
    }

    /// The directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn keys_are_checked() {
        for good in ["f-0b7c-t", "l_ab12", "A9"] {
            assert!(valid_blob_key(good), "{good}");
        }
        for bad in ["", ".x", "-x", "a/b", "a.b", "..", &"a".repeat(129)] {
            assert!(!valid_blob_key(bad), "{bad}");
        }
    }

    #[test]
    fn put_then_get_and_survives_reopen() {
        let t = temp();
        let dir = t.path().join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        c.put("a", b"hello").unwrap();
        assert_eq!(c.get("a").as_deref(), Some(&b"hello"[..]));
        assert_eq!(c.get("missing"), None);
        assert_eq!(c.get("../etc"), None);
        drop(c);
        let c = BlobCache::open(dir, 1024).unwrap();
        assert_eq!(c.used(), 5);
        assert_eq!(c.get("a").as_deref(), Some(&b"hello"[..]));
    }

    /// A use that comes before the listing sees the blobs of earlier runs.
    #[test]
    fn a_cache_not_listed_yet_answers_as_a_listed_one() {
        let t = temp();
        let dir = t.path().join("blobs");
        BlobCache::open(dir.clone(), 1024)
            .unwrap()
            .put("a", b"hello")
            .unwrap();
        let c = BlobCache::unlisted(dir, 1024);
        c.put("b", b"new").unwrap();
        assert_eq!(c.get("a").as_deref(), Some(&b"hello"[..]));
        c.list().unwrap();
        assert_eq!(c.used(), 8, "both, each once");
        assert_eq!(c.get("b").as_deref(), Some(&b"new"[..]));
    }

    /// Edge case: a sign-out closes the cache before it was listed. Its
    /// folder may be going, so nothing in it is touched any more.
    #[test]
    fn a_cache_closed_before_it_was_listed_leaves_the_folder_alone() {
        let t = temp();
        let left = t.path().join(".cut.tmp");
        std::fs::write(&left, b"x").unwrap();
        let c = BlobCache::unlisted(t.path().to_path_buf(), 1024);
        c.close();
        c.list().unwrap();
        assert_eq!(c.get("a"), None);
        c.put("a", b"hello").unwrap();
        assert!(left.exists(), "a listing deletes such a file");
        assert!(!t.path().join("a").exists());
    }

    #[test]
    fn oldest_unused_blobs_go_first_past_the_cap() {
        let t = temp();
        let c = BlobCache::open(t.path().join("b"), 800).unwrap();
        for k in ["a", "b", "c", "d"] {
            c.put(k, &[0u8; 100]).unwrap();
        }
        assert!(c.get("a").is_some(), "a is now the newest use");
        for k in ["e", "f", "g", "h", "i"] {
            c.put(k, &[0u8; 100]).unwrap();
        }
        assert!(c.used() <= 800);
        assert!(c.get("a").is_some());
        assert!(c.get("b").is_none());
        assert!(
            !t.path().join("b").join("b").exists(),
            "evicted file removed"
        );
        c.put("huge", &[0u8; 101]).unwrap();
        assert!(c.get("huge").is_none(), "over an eighth of the cap");
    }

    #[test]
    fn a_removed_blob_is_gone_and_no_longer_counted() {
        let t = temp();
        let c = BlobCache::open(t.path().join("b"), 1024).unwrap();
        c.put("a", b"hello").unwrap();
        c.remove("a");
        c.remove("../x");
        assert_eq!(c.get("a"), None);
        assert_eq!(c.used(), 0);
        assert!(!t.path().join("b").join("a").exists());
    }

    /// Edge case: sign-out closes the cache and removes the directory; a put
    /// after that (a load finishing late) creates nothing.
    #[test]
    fn a_closed_cache_writes_nothing_after_its_directory_is_removed() {
        let t = temp();
        let dir = t.path().join("acct").join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        c.put("a", b"x").unwrap();
        c.close();
        crate::remove_dir_if_present(&t.path().join("acct")).unwrap();
        c.put("b", b"y").unwrap();
        assert_eq!(c.get("a"), None);
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn files_and_directory_are_owner_only() {
        let t = temp();
        let dir = t.path().join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        c.put("a", b"x").unwrap();
        assert!(owncord_platform::is_owner_only(&dir).unwrap());
        assert!(owncord_platform::is_owner_only(&dir.join("a")).unwrap());
    }

    #[test]
    fn a_file_deleted_behind_its_back_reads_as_missing() {
        let t = temp();
        let dir = t.path().join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        c.put("a", b"xyz").unwrap();
        std::fs::remove_file(dir.join("a")).unwrap();
        assert_eq!(c.get("a"), None);
        assert_eq!(c.used(), 0);
    }

    /// Edge case: the power went before a picture was on the disk. It reads
    /// as missing, so it is fetched again instead of failing to show.
    #[test]
    fn a_blob_a_power_cut_left_torn_is_dropped() {
        let t = temp();
        let dir = t.path().join("blobs");
        std::fs::create_dir_all(&dir).unwrap();
        let mut half = b"GIF89a".to_vec();
        half.resize(5_000, 0);
        for (key, bytes) in [("empty", &[][..]), ("half", &half), ("zero", &[0; 9])] {
            std::fs::write(dir.join(key), bytes).unwrap();
        }
        let c = BlobCache::open(dir.clone(), 1024 * 1024).unwrap();
        for key in ["empty", "half", "zero"] {
            assert_eq!(c.get(key), None, "{key}");
            assert!(!dir.join(key).exists(), "{key}");
        }
        assert_eq!(c.used(), 0);
        c.put("half", &half).unwrap();
        assert_eq!(c.get("half"), Some(half), "written in this run: whole");
    }

    #[test]
    fn a_clear_empties_the_folder_and_the_cache_goes_on() {
        let t = temp();
        let dir = t.path().join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        assert!(c.clear(), "a missing folder is empty");
        c.put("a", b"xyz").unwrap();
        c.put("b", b"xyz").unwrap();
        std::fs::write(dir.join("not a blob"), b"x").unwrap();
        assert!(c.clear());
        assert_eq!((c.get("a"), c.used()), (None, 0));
        assert!(!dir.join("b").exists());
        assert!(dir.join("not a blob").exists(), "only blobs go");
        c.put("a", b"new").unwrap();
        assert_eq!(c.get("a").as_deref(), Some(b"new".as_slice()));
        c.close();
        assert!(c.clear());
        assert!(dir.join("a").exists(), "a closed cache deletes nothing");
    }

    /// Edge case: an account signs in while its folder is cleared.
    #[test]
    fn a_cache_opened_while_the_folders_are_cleared_recovers() {
        let t = temp();
        let paths = AppPaths::from_root(t.path());
        let blobs = |server: &str, user| {
            let [_, cache] = paths.account_dirs(server, user).unwrap();
            cache.join(BLOBS_DIR)
        };
        let caches = [blobs("aa", 1), blobs("aa", 2), blobs("bb", 1)].map(|dir| {
            let c = BlobCache::open(dir, 1024).unwrap();
            c.put("a", b"xyz").unwrap();
            c
        });
        let other = caches[2].dir().parent().unwrap().join("opened");
        std::fs::write(&other, b"x").unwrap();
        assert!(clear_blob_folders(&paths));
        assert!(caches.iter().all(|c| !c.dir().join("a").exists()));
        assert!(other.exists(), "other files of the account stay");
        assert_eq!((caches[1].get("a"), caches[1].used()), (None, 0));
        caches[1].put("a", b"new").unwrap();
        assert!(caches[1].get("a").is_some());
        assert!(clear_blob_folders(&AppPaths::from_root(
            &t.path().join("none")
        )));
    }

    /// Edge case: a connect that opens the cache while a sign-out removes
    /// the folder. Opening creates nothing; only a write does.
    #[test]
    fn opening_never_creates_the_folder() {
        let t = temp();
        let dir = t.path().join("acct").join("blobs");
        let c = BlobCache::open(dir.clone(), 1024).unwrap();
        assert!(!t.path().join("acct").exists());
        assert_eq!(c.get("a"), None);
        c.put("a", b"x").unwrap();
        assert!(dir.join("a").exists());
    }

    #[test]
    fn opening_drops_crash_temps_and_what_is_over_the_cap() {
        let t = temp();
        let dir = t.path().join("blobs");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".a.x1y2.tmp"), b"half").unwrap();
        for (k, at) in [("old", 1_000), ("mid", 2_000), ("new", 3_000)] {
            let f = dir.join(k);
            std::fs::write(&f, [1u8; 100]).unwrap();
            let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(at);
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        let c = BlobCache::open(dir.clone(), 250).unwrap();
        assert!(!dir.join(".a.x1y2.tmp").exists());
        assert!(!dir.join("old").exists());
        assert_eq!(c.used(), 200);
        assert!(c.get("mid").is_some() && c.get("new").is_some());
    }
}
