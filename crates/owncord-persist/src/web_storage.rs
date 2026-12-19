//! Read-only access to the current client's webview `localStorage`, for the
//! one-time settings import (section 11.4, D-183).
//!
//! The current client keeps its preferences in the webview's `localStorage`:
//! WebView2 (Windows) stores it as a Chromium LevelDB under
//! `<local data>/com.owncord.client/EBWebView/Default/Local Storage/leveldb`,
//! WebKitGTK (Linux) as SQLite files under `<data>/com.owncord.client`
//! (`localstorage/*.localstorage`, or `storage/**/LocalStorage/
//! localstorage.sqlite3` on newer WebKitGTK).
//!
//! Each store is copied into a private temporary folder and read from
//! there, so the current client's files are never opened for writing or
//! locked, even while it runs. Only keys that start with the caller's
//! prefix are kept, and the reads are capped.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::error::PersistError;
use crate::paths::CURRENT_CLIENT_ID;

/// Most entries kept from one store.
pub const MAX_WEB_STORAGE_ENTRIES: usize = 512;
/// Longest key or value kept, in bytes of UTF-8.
pub const MAX_WEB_STORAGE_VALUE_BYTES: usize = 64 * 1024;
/// Most bytes copied out of one store; a larger store is not read.
pub const MAX_WEB_STORAGE_COPY_BYTES: u64 = 64 * 1024 * 1024;
/// How deep the WebKitGTK `storage` folder is searched.
const WEBKIT_STORAGE_DEPTH: usize = 6;

/// One `localStorage` store of the current client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebStore {
    /// A Chromium (WebView2) `Local Storage/leveldb` folder.
    Chromium(PathBuf),
    /// A WebKitGTK `localStorage` SQLite file.
    WebKit(PathBuf),
}

impl WebStore {
    fn path(&self) -> &Path {
        match self {
            Self::Chromium(p) | Self::WebKit(p) => p,
        }
    }
}

/// The current client's `localStorage` stores that exist on this PC, oldest
/// first, so a reader that lets later entries win keeps the newest values.
#[must_use]
pub fn current_client_web_stores() -> Vec<WebStore> {
    let Some(base) = directories::BaseDirs::new() else {
        return Vec::new();
    };
    let mut roots = vec![base.data_local_dir().join(CURRENT_CLIENT_ID)];
    let data = base.data_dir().join(CURRENT_CLIENT_ID);
    if !roots.contains(&data) {
        roots.push(data);
    }
    web_stores_in(&roots)
}

/// The `localStorage` stores under the app data folders `roots`, oldest
/// first.
#[must_use]
pub fn web_stores_in(roots: &[PathBuf]) -> Vec<WebStore> {
    let mut found = Vec::new();
    for root in roots {
        let chromium = root
            .join("EBWebView")
            .join("Default")
            .join("Local Storage")
            .join("leveldb");
        if chromium.is_dir() {
            found.push(WebStore::Chromium(chromium));
        }
        if let Ok(dir) = fs::read_dir(root.join("localstorage")) {
            for entry in dir.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|e| e == "localstorage") && path.is_file() {
                    found.push(WebStore::WebKit(path));
                }
            }
        }
        find_webkit_storage(&root.join("storage"), WEBKIT_STORAGE_DEPTH, &mut found);
    }
    found.sort_by_key(|s| modified(s.path()));
    found
}

fn find_webkit_storage(dir: &Path, depth: usize, found: &mut Vec<WebStore>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth > 0 {
            find_webkit_storage(&path, depth - 1, found);
        } else if kind.is_file()
            && entry.file_name() == "localstorage.sqlite3"
            && dir.file_name().is_some_and(|n| n == "LocalStorage")
        {
            found.push(WebStore::WebKit(path));
        }
    }
}

fn modified(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The entries of `store` whose key starts with `prefix`, at most
/// [`MAX_WEB_STORAGE_ENTRIES`]; an entry with a key or value over
/// [`MAX_WEB_STORAGE_VALUE_BYTES`] is left out.
///
/// # Errors
///
/// [`PersistError::Io`] when the store cannot be copied, and
/// [`PersistError::Corrupt`] when it cannot be read or is over
/// [`MAX_WEB_STORAGE_COPY_BYTES`].
pub fn read_web_store(
    store: &WebStore,
    prefix: &str,
) -> Result<BTreeMap<String, String>, PersistError> {
    let scratch = tempfile::tempdir().map_err(|source| PersistError::Io {
        file: "temporary folder".to_owned(),
        source,
    })?;
    let mut out = Entries::new(prefix);
    match store {
        WebStore::Chromium(dir) => {
            copy_folder(dir, scratch.path())?;
            read_chromium(scratch.path(), &mut out)?;
        }
        WebStore::WebKit(file) => {
            let copy = copy_sqlite(file, scratch.path())?;
            read_webkit(&copy, &mut out)?;
        }
    }
    Ok(out.map)
}

struct Entries<'a> {
    prefix: &'a str,
    map: BTreeMap<String, String>,
}

impl<'a> Entries<'a> {
    fn new(prefix: &'a str) -> Self {
        Self {
            prefix,
            map: BTreeMap::new(),
        }
    }

    fn offer(&mut self, key: String, value: String) {
        if !key.starts_with(self.prefix)
            || key.len() > MAX_WEB_STORAGE_VALUE_BYTES
            || value.len() > MAX_WEB_STORAGE_VALUE_BYTES
        {
            return;
        }
        if self.map.len() < MAX_WEB_STORAGE_ENTRIES || self.map.contains_key(&key) {
            self.map.insert(key, value);
        }
    }
}

fn corrupt(file: &str) -> PersistError {
    PersistError::Corrupt {
        file: file.to_owned(),
    }
}

fn io(file: &str) -> impl FnOnce(std::io::Error) -> PersistError + '_ {
    move |source| PersistError::Io {
        file: file.to_owned(),
        source,
    }
}

const CHROMIUM_NAME: &str = "Local Storage";
const WEBKIT_NAME: &str = "localstorage";

/// Copies the regular files of `from` (not its lock file) into `to`.
fn copy_folder(from: &Path, to: &Path) -> Result<(), PersistError> {
    let mut total = 0u64;
    for entry in fs::read_dir(from).map_err(io(CHROMIUM_NAME))? {
        let entry = entry.map_err(io(CHROMIUM_NAME))?;
        let kind = entry.file_type().map_err(io(CHROMIUM_NAME))?;
        if !kind.is_file() || entry.file_name() == "LOCK" {
            continue;
        }
        total += entry.metadata().map_err(io(CHROMIUM_NAME))?.len();
        if total > MAX_WEB_STORAGE_COPY_BYTES {
            return Err(corrupt(CHROMIUM_NAME));
        }
        fs::copy(entry.path(), to.join(entry.file_name())).map_err(io(CHROMIUM_NAME))?;
    }
    Ok(())
}

/// Copies a SQLite file and its write-ahead log, if any, into `to`; returns
/// the copy's path.
fn copy_sqlite(file: &Path, to: &Path) -> Result<PathBuf, PersistError> {
    let size = fs::metadata(file).map_err(io(WEBKIT_NAME))?.len();
    if size > MAX_WEB_STORAGE_COPY_BYTES {
        return Err(corrupt(WEBKIT_NAME));
    }
    let copy = to.join("store.sqlite3");
    fs::copy(file, &copy).map_err(io(WEBKIT_NAME))?;
    let mut wal = file.as_os_str().to_owned();
    wal.push("-wal");
    let wal = PathBuf::from(wal);
    if wal.is_file() {
        if fs::metadata(&wal).map_err(io(WEBKIT_NAME))?.len() > MAX_WEB_STORAGE_COPY_BYTES {
            return Err(corrupt(WEBKIT_NAME));
        }
        fs::copy(&wal, to.join("store.sqlite3-wal")).map_err(io(WEBKIT_NAME))?;
    }
    Ok(copy)
}

/// Chromium keys are `_<origin>\0<kind><key>` and values `<kind><text>`,
/// where kind 1 is Latin-1 and kind 0 is UTF-16LE.
fn read_chromium(dir: &Path, out: &mut Entries<'_>) -> Result<(), PersistError> {
    use rusty_leveldb::{DB, LdbIterator, Options};
    let options = Options {
        create_if_missing: false,
        ..Options::default()
    };
    let mut db = DB::open(dir, options).map_err(|_| corrupt(CHROMIUM_NAME))?;
    let mut it = db.new_iter().map_err(|_| corrupt(CHROMIUM_NAME))?;
    while let Some((key, value)) = it.next() {
        let Some(rest) = key.strip_prefix(b"_") else {
            continue;
        };
        let Some(split) = rest.iter().position(|b| *b == 0) else {
            continue;
        };
        if let (Some(k), Some(v)) = (chromium_text(&rest[split + 1..]), chromium_text(&value)) {
            out.offer(k, v);
        }
    }
    Ok(())
}

fn chromium_text(bytes: &[u8]) -> Option<String> {
    let (kind, text) = bytes.split_first()?;
    match kind {
        1 => Some(text.iter().map(|b| char::from(*b)).collect()),
        0 => utf16le(text),
        _ => None,
    }
}

fn utf16le(bytes: &[u8]) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units: Vec<u16> = pairs.iter().map(|c| u16::from_le_bytes(*c)).collect();
    String::from_utf16(&units).ok()
}

/// WebKit keeps `ItemTable(key TEXT, value BLOB)`, the value as UTF-16LE.
fn read_webkit(file: &Path, out: &mut Entries<'_>) -> Result<(), PersistError> {
    use rusqlite::types::ValueRef;
    let db = rusqlite::Connection::open(file).map_err(|_| corrupt(WEBKIT_NAME))?;
    let mut query = db
        .prepare("SELECT key, value FROM ItemTable")
        .map_err(|_| corrupt(WEBKIT_NAME))?;
    let mut rows = query.query([]).map_err(|_| corrupt(WEBKIT_NAME))?;
    while let Some(row) = rows.next().map_err(|_| corrupt(WEBKIT_NAME))? {
        let key = match row.get_ref(0) {
            Ok(ValueRef::Text(t)) => std::str::from_utf8(t).ok().map(str::to_owned),
            _ => None,
        };
        let value = match row.get_ref(1) {
            Ok(ValueRef::Blob(b)) => utf16le(b),
            Ok(ValueRef::Text(t)) => std::str::from_utf8(t).ok().map(str::to_owned),
            _ => None,
        };
        if let (Some(k), Some(v)) = (key, value) {
            out.offer(k, v);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name)
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// A store written by Chromium itself (its log, not yet compacted).
    #[test]
    fn a_chromium_store_reads_latin1_and_utf16_values() {
        let dir = fixture("chromium-local-storage");
        let before = fs::read(dir.join("000003.log")).unwrap();
        let got = read_web_store(&WebStore::Chromium(dir.clone()), "owncord:").unwrap();
        assert_eq!(got.get("owncord:theme:active").unwrap(), "midnight");
        assert_eq!(got.get("owncord:settings:fontSize").unwrap(), "18");
        assert_eq!(
            got.get("owncord:settings:note").unwrap(),
            "\"h\u{e9}llo \u{2713}\""
        );
        assert!(
            !got.contains_key("other:key"),
            "other prefixes are left out"
        );
        assert_eq!(fs::read(dir.join("000003.log")).unwrap(), before);
        assert!(!dir.join("LOCK").exists(), "the original is never locked");
    }

    fn webkit_store(path: &Path, rows: &[(&str, &[u8])]) {
        let db = rusqlite::Connection::open(path).unwrap();
        db.execute_batch(
            "CREATE TABLE ItemTable (key TEXT UNIQUE ON CONFLICT REPLACE, \
             value BLOB NOT NULL ON CONFLICT FAIL)",
        )
        .unwrap();
        for (k, v) in rows {
            db.execute("INSERT INTO ItemTable VALUES (?1, ?2)", (k, v))
                .unwrap();
        }
    }

    #[test]
    fn webkit_stores_are_found_and_read_oldest_first() {
        let root = tempfile::tempdir().unwrap();
        let legacy = root.path().join("localstorage");
        fs::create_dir_all(&legacy).unwrap();
        let old = legacy.join("tauri_localhost_0.localstorage");
        webkit_store(&old, &[("owncord:settings:fontSize", &utf16("14"))]);
        let deep = root.path().join("storage/aa/bb/LocalStorage");
        fs::create_dir_all(&deep).unwrap();
        let new = deep.join("localstorage.sqlite3");
        let big = "x".repeat(MAX_WEB_STORAGE_VALUE_BYTES + 1);
        webkit_store(
            &new,
            &[
                ("owncord:settings:fontSize", &utf16("18")),
                ("owncord:settings:big", &utf16(&big)),
                ("unrelated", &utf16("1")),
            ],
        );
        let past = SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();

        let stores = web_stores_in(&[root.path().to_owned()]);
        assert_eq!(
            stores,
            vec![WebStore::WebKit(old.clone()), WebStore::WebKit(new.clone())]
        );
        let got = read_web_store(&stores[1], "owncord:").unwrap();
        assert_eq!(got.len(), 1, "too long and other keys are left out");
        assert_eq!(got.get("owncord:settings:fontSize").unwrap(), "18");
    }

    #[test]
    fn a_broken_store_is_corrupt_not_a_panic() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("x.localstorage");
        fs::write(&file, b"not a database").unwrap();
        assert!(matches!(
            read_web_store(&WebStore::WebKit(file), "owncord:"),
            Err(PersistError::Corrupt { .. })
        ));
        let dir = root.path().join("leveldb");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("CURRENT"), b"MANIFEST-000009\n").unwrap();
        assert!(matches!(
            read_web_store(&WebStore::Chromium(dir), "owncord:"),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
