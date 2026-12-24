//! Secrets in files, for a computer without an OS keychain (KEY-4, D-486).
//!
//! Only after the user chose it. Each secret is a file of its own, sealed
//! under a random key that lies beside it, all owner-only: that keeps
//! secrets out of plain text on disk, not from someone who can read the
//! user's files, which is what the user is told. The key file is also the
//! record of the choice, and it goes with the last secret.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use owncord_crypto::FileKey;
use owncord_persist::{AppPaths, read_capped, server_key_hash, write_atomic};
use owncord_platform::keychain::MAX_SECRET_BYTES;
use owncord_platform::{
    AccountKind, Keychain, KeychainAccount, PlatformError, SecretBackend, restrict_to_owner,
};
use secrecy::SecretString;
use zeroize::Zeroizing;

/// What every file is sealed for.
const CONTEXT: &[u8] = b"owncord sign-ins 1";
const KEY_FILE: &str = "key";
const SEALED: &str = "sealed";
/// The most read of a file: a secret, its account name and the seal.
const MAX_FILE_BYTES: u64 = 2 * MAX_SECRET_BYTES as u64;

/// The files in one folder.
#[derive(Debug)]
pub(crate) struct SealedFiles {
    dir: PathBuf,
    /// One change at a time: the last secret takes the key with it.
    turn: Mutex<()>,
}

impl SealedFiles {
    fn at(paths: &AppPaths) -> Self {
        Self {
            dir: paths.sign_ins_dir(),
            turn: Mutex::default(),
        }
    }

    /// The files the user chose before; `None` when they did not.
    pub(crate) fn chosen(paths: &AppPaths) -> Option<Self> {
        let files = Self::at(paths);
        files.key_path().exists().then_some(files)
    }

    /// Makes the folder and its key: the user chose files.
    pub(crate) fn choose(paths: &AppPaths) -> Result<Self, PlatformError> {
        let files = Self::at(paths);
        files.key_or_new()?;
        Ok(files)
    }

    fn key_path(&self) -> PathBuf {
        self.dir.join(KEY_FILE)
    }

    fn path_of(&self, account: &str) -> PathBuf {
        self.dir
            .join(server_key_hash(account))
            .with_extension(SEALED)
    }

    /// The key; `None` when there is none.
    fn key(&self) -> Result<Option<FileKey>, PlatformError> {
        let Some(bytes) = read(&self.key_path())? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| PlatformError::BadData)?;
        let key = FileKey::from_text(text).map_err(|_| PlatformError::BadData)?;
        Ok(Some(key))
    }

    fn key_or_new(&self) -> Result<FileKey, PlatformError> {
        match self.key() {
            Ok(Some(key)) => return Ok(key),
            // Nothing sealed under a key that is broken opens any more.
            Ok(None) | Err(PlatformError::BadData) => {}
            Err(e) => return Err(e),
        }
        // What an older key sealed only keeps the new one from going with
        // the last secret.
        for lost in self.sealed_files()? {
            remove(&lost)?;
        }
        std::fs::create_dir_all(&self.dir).map_err(|_| PlatformError::Backend)?;
        restrict_to_owner(&self.dir).map_err(|_| PlatformError::Backend)?;
        let key = FileKey::generate().map_err(|_| PlatformError::Backend)?;
        write_atomic(&self.key_path(), key.to_text().as_bytes())
            .map_err(|_| PlatformError::Backend)?;
        Ok(key)
    }

    fn sealed_files(&self) -> Result<Vec<PathBuf>, PlatformError> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(_) => return Err(PlatformError::Backend),
        };
        let mut found = Vec::new();
        for entry in entries {
            let path = entry.map_err(|_| PlatformError::Backend)?.path();
            if path.extension().is_some_and(|x| x == SEALED) {
                found.push(path);
            }
        }
        Ok(found)
    }

    /// Everything kept, by account name; what does not open is left out.
    fn all(&self) -> Result<Vec<(KeychainAccount, SecretString)>, PlatformError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(key) = self.key()? else {
            return Ok(Vec::new());
        };
        let mut found = Vec::new();
        for path in self.sealed_files()? {
            let Some(bytes) = read(&path)? else {
                continue;
            };
            if let Ok((name, secret)) = open(&key, &bytes)
                && let Some(account) = KeychainAccount::parse(&name)
            {
                found.push((account, secret));
            }
        }
        Ok(found)
    }

    /// Moves everything to `keychain`, which opens now, and removes the
    /// files. `false` when something did not arrive or the key stayed: the
    /// files are in use and the keychain keeps no copy.
    pub(crate) async fn move_to(self: Arc<Self>, keychain: &Keychain) -> bool {
        let files = Arc::clone(&self);
        let found = tokio::task::spawn_blocking(move || files.all()).await;
        let Ok(Ok(found)) = found else {
            return false;
        };
        let mut copied = Vec::new();
        let mut arrived = true;
        for (account, secret) in found {
            // What was used last is in the files, except for the voice
            // identity: others trust the one the keychain already had.
            if is_identity(&account) {
                match keychain.get(&account).await {
                    Ok(Some(_)) => continue,
                    Ok(None) => {}
                    Err(_) => {
                        arrived = false;
                        break;
                    }
                }
            }
            copied.push(account.clone());
            if keychain.set(&account, secret).await.is_err() {
                arrived = false;
                break;
            }
        }
        // Without the key the rest is only waste, so the move cannot run
        // twice and bring back what was removed since.
        let files = Arc::clone(&self);
        let key_gone = move || remove(&files.key_path()).is_ok();
        if arrived && tokio::task::spawn_blocking(key_gone).await.unwrap_or(false) {
            let rest = move || owncord_persist::remove_dir_if_present(&self.dir).is_ok();
            if !tokio::task::spawn_blocking(rest).await.unwrap_or(false) {
                tracing::warn!("the sign-in files were not removed after moving them");
            }
            return true;
        }
        for account in copied {
            if keychain.delete(&account).await.is_err() {
                tracing::warn!("a copy of a sign-in stayed in the keychain");
            }
        }
        false
    }
}

impl SecretBackend for SealedFiles {
    fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(bytes) = read(&self.path_of(account))? else {
            return Ok(None);
        };
        let key = self.key()?.ok_or(PlatformError::BadData)?;
        let (name, secret) = open(&key, &bytes)?;
        if name != account {
            return Err(PlatformError::BadData);
        }
        Ok(Some(secret))
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        let key = self.key_or_new()?;
        let plain = Zeroizing::new(format!("{account}\n{secret}"));
        let sealed = key
            .seal(CONTEXT, plain.as_bytes())
            .map_err(|_| PlatformError::Backend)?;
        write_atomic(&self.path_of(account), &sealed).map_err(|_| PlatformError::Backend)
    }

    fn delete(&self, account: &str) -> Result<(), PlatformError> {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        remove(&self.path_of(account))?;
        // The secret is gone either way; the key only goes when it is
        // certain that nothing needs it.
        match self.sealed_files() {
            Ok(left) if left.is_empty() => remove(&self.key_path()),
            _ => Ok(()),
        }
    }
}

fn is_identity(account: &KeychainAccount) -> bool {
    let kind = account.as_str().split_once(':').map(|(kind, _)| kind);
    kind == Some(AccountKind::Identity.prefix())
}

/// The account name and the secret in a sealed file.
fn open(key: &FileKey, sealed: &[u8]) -> Result<(String, SecretString), PlatformError> {
    let plain = key
        .open(CONTEXT, sealed)
        .map_err(|_| PlatformError::BadData)?;
    let text = std::str::from_utf8(&plain).map_err(|_| PlatformError::BadData)?;
    let (name, secret) = text.split_once('\n').ok_or(PlatformError::BadData)?;
    Ok((name.to_owned(), SecretString::from(secret)))
}

fn read(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, PlatformError> {
    read_capped(path, MAX_FILE_BYTES)
        .map(|b| b.map(Zeroizing::new))
        .map_err(|_| PlatformError::Backend)
}

fn remove(path: &Path) -> Result<(), PlatformError> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(PlatformError::Backend),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use owncord_platform::KeyringBackend;
    use owncord_proto::UserId;
    use secrecy::ExposeSecret as _;

    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("oc-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn account(kind: AccountKind) -> KeychainAccount {
        KeychainAccount::new(kind, UserId::new(7).unwrap(), "chat.example:8443").unwrap()
    }

    fn secret(text: &str) -> SecretString {
        SecretString::from(text)
    }

    /// Every file under `dir`, as one text.
    fn on_disk(files: &SealedFiles) -> String {
        let read = |p: PathBuf| String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned();
        let entries = std::fs::read_dir(&files.dir).unwrap().flatten();
        entries.map(|e| read(e.path())).collect()
    }

    #[tokio::test]
    async fn secrets_come_back_after_a_restart_and_leave_nothing_behind() {
        let scratch = Scratch::new("sealed");
        let paths = AppPaths::from_root(scratch.path());
        assert!(SealedFiles::chosen(&paths).is_none(), "nobody chose it");

        let first = Keychain::new(Arc::new(SealedFiles::choose(&paths).unwrap()));
        let (token, password) = (account(AccountKind::Token), account(AccountKind::Password));
        first.set(&token, secret("tok-1")).await.unwrap();
        first.set(&password, secret("a\nb ü")).await.unwrap();

        let files = SealedFiles::chosen(&paths).expect("chosen before");
        let text = on_disk(&files);
        assert!(!text.contains("tok-1") && !text.contains("chat.example"));
        for entry in std::fs::read_dir(&files.dir).unwrap().flatten() {
            assert!(owncord_platform::is_owner_only(&entry.path()).unwrap());
        }
        let again = Keychain::new(Arc::new(files));
        let read = again.get(&password).await.unwrap().unwrap();
        assert_eq!(read.expose_secret(), "a\nb ü");
        again.delete(&password).await.unwrap();
        assert!(again.get(&password).await.unwrap().is_none());
        assert!(SealedFiles::chosen(&paths).is_some());
        // With the last one the choice goes, and the next one brings it back.
        again.delete(&token).await.unwrap();
        assert!(SealedFiles::chosen(&paths).is_none());
        again.set(&token, secret("tok-2")).await.unwrap();
        assert!(SealedFiles::chosen(&paths).is_some());
    }

    /// What an earlier build sealed still opens (D-553).
    #[test]
    fn the_saved_format_stays() {
        let saved = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/saved");
        let files = SealedFiles::chosen(&AppPaths::from_root(&saved)).unwrap();
        let read = files.get("token:7@chat.example.org").unwrap().unwrap();
        assert_eq!(read.expose_secret(), "tok-1");
    }

    /// Edge case: a file moved to another account's name, a changed one and
    /// a lost key open nothing, and a new secret can still be kept.
    #[tokio::test]
    async fn files_that_were_touched_open_nothing() {
        let scratch = Scratch::new("sealed-bad");
        let paths = AppPaths::from_root(scratch.path());
        let files = SealedFiles::choose(&paths).unwrap();
        files.set("token:7@a", "one").unwrap();
        std::fs::copy(files.path_of("token:7@a"), files.path_of("token:8@a")).unwrap();
        assert_eq!(files.get("token:8@a").unwrap_err(), PlatformError::BadData);

        std::fs::write(files.key_path(), "not a key").unwrap();
        assert_eq!(files.get("token:7@a").unwrap_err(), PlatformError::BadData);
        files.set("token:7@a", "two").unwrap();
        let read = files.get("token:7@a").unwrap().unwrap();
        assert_eq!(read.expose_secret(), "two");
        assert!(files.get("token:8@a").unwrap().is_none(), "swept");
        files.delete("token:7@a").unwrap();
        assert!(SealedFiles::chosen(&paths).is_none());
    }

    /// Edge case: a folder that cannot be listed is not an empty one, so
    /// the key stays.
    #[test]
    fn a_folder_that_cannot_be_listed_is_not_empty() {
        let scratch = Scratch::new("sealed-list");
        let files = SealedFiles::at(&AppPaths::from_root(scratch.path()));
        assert!(files.sealed_files().unwrap().is_empty(), "no folder yet");
        std::fs::create_dir_all(files.dir.parent().unwrap()).unwrap();
        std::fs::write(&files.dir, "in the way").unwrap();
        assert!(files.sealed_files().is_err());
    }

    /// A keychain that opens later takes everything over; one that refuses
    /// leaves the files in use.
    #[tokio::test]
    async fn a_keychain_that_opens_takes_the_files_over() {
        /// Takes one secret and refuses the next.
        struct Full(KeyringBackend, AtomicBool);
        impl SecretBackend for Full {
            fn get(&self, account: &str) -> Result<Option<SecretString>, PlatformError> {
                self.0.get(account)
            }
            fn set(&self, account: &str, secret: &str) -> Result<(), PlatformError> {
                if self.1.swap(true, Ordering::Relaxed) {
                    return Err(PlatformError::Denied);
                }
                self.0.set(account, secret)
            }
            fn delete(&self, account: &str) -> Result<(), PlatformError> {
                self.0.delete(account)
            }
        }
        let scratch = Scratch::new("sealed-move");
        let paths = AppPaths::from_root(scratch.path());
        let files = Arc::new(SealedFiles::choose(&paths).unwrap());
        let token = account(AccountKind::Token);
        files.set(token.as_str(), "tok").unwrap();

        let password = account(AccountKind::Password);
        files.set(password.as_str(), "pass").unwrap();
        let identity = account(AccountKind::Identity);
        files.set(identity.as_str(), "new identity").unwrap();

        let store = KeyringBackend::in_memory().unwrap();
        let full = Keychain::new(Arc::new(Full(store, AtomicBool::new(false))));
        assert!(!Arc::clone(&files).move_to(&full).await);
        assert!(files.get(token.as_str()).unwrap().is_some());
        for account in [&token, &password, &identity] {
            assert!(full.get(account).await.unwrap().is_none(), "no copy stays");
        }

        let open = Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()));
        open.set(&token, secret("older")).await.unwrap();
        open.set(&identity, secret("trusted")).await.unwrap();
        assert!(files.move_to(&open).await);
        let read = open.get(&token).await.unwrap().unwrap();
        assert_eq!(read.expose_secret(), "tok");
        let read = open.get(&identity).await.unwrap().unwrap();
        assert_eq!(read.expose_secret(), "trusted", "others know this one");
        assert!(SealedFiles::chosen(&paths).is_none());
    }
}
