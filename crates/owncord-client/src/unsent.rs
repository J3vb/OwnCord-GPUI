//! What an account wrote and did not send, kept across a restart (sections
//! 4.6 and 11.3): `outbox.sealed` in the account folder, sealed under a
//! random key in the OS keychain. Without a usable keychain nothing is kept.
//!
//! Changes are written behind, [`SAVE_DELAY`] after the first one, and once
//! more when the session ends. Every access runs inside the account
//! folder's gate ([`WarmFile::while_open`]), so sign-out and forget end it
//! together with the warm start and nothing brings the file back.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use owncord_core::outbox::{StoredSend, UnsentSink};
use owncord_core::{ReplyTo, Unsent};
use owncord_crypto::FileKey;
use owncord_persist::{UnsentFile, UnsentSend, write_atomic};
use owncord_platform::keychain::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, UserId};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::warm::{WarmFile, prepare_dir};

/// How long changes gather before a write.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// The wait after a failed write.
const RETRY_DELAY: Duration = Duration::from_secs(10);

/// One session's unsent text and its file. Writing stops when this drops.
pub(crate) struct UnsentStore {
    shared: Arc<Shared>,
    _writer: DropGuard,
}

struct Shared {
    folder: WarmFile,
    key: FileKey,
    /// The account the file is sealed for.
    context: Vec<u8>,
    state: Mutex<State>,
    changed: Notify,
}

#[derive(Default)]
struct State {
    file: UnsentFile,
    /// `file` differs from the disk.
    dirty: bool,
}

impl UnsentStore {
    /// Opens the file of `user` at `host` in `folder`, reads what the last
    /// run left and starts writing behind. `None` when the keychain has no
    /// usable key: nothing is then kept, and a file already there stays.
    pub(crate) async fn open(
        folder: WarmFile,
        keychain: &Keychain,
        user: UserId,
        host: &str,
    ) -> Option<Self> {
        let key = match load_key(keychain, user, host).await {
            Ok(key) => key,
            Err(reason) => {
                tracing::warn!(reason, "unsent messages are not kept across a restart");
                return None;
            }
        };
        let context = format!("{}@{host}", user.get()).into_bytes();
        let shared = tokio::task::spawn_blocking(move || {
            let file = folder
                .while_open(|dir| read(dir, &key, &context))
                .unwrap_or_default();
            Shared {
                folder,
                key,
                context,
                state: Mutex::new(State { file, dirty: false }),
                changed: Notify::new(),
            }
        })
        .await
        .ok()?;
        let shared = Arc::new(shared);
        let stop = CancellationToken::new();
        tokio::spawn(write_behind(Arc::clone(&shared), stop.clone()));
        Some(Self {
            shared,
            _writer: stop.drop_guard(),
        })
    }

    /// The messages the last run left, and where the session reports its
    /// own.
    pub(crate) fn for_session(&self) -> Unsent {
        let seed = self
            .shared
            .state()
            .file
            .sends
            .iter()
            .filter_map(from_file)
            .collect();
        Unsent {
            seed,
            sink: Arc::clone(&self.shared) as _,
        }
    }

    /// Writes what is not on disk yet (the session ended).
    pub(crate) async fn finish(self) {
        self.shared.save().await;
    }
}

impl Shared {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the newest state unless it is on disk. `false` only when the
    /// write failed.
    async fn save(self: &Arc<Self>) -> bool {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            // A closed folder counts as saved: the account was signed out.
            this.folder
                .while_open(|dir| this.write(dir))
                .unwrap_or(true)
        })
        .await
        .unwrap_or(false)
    }

    fn write(&self, dir: &Path) -> bool {
        let file = {
            let mut state = self.state();
            if !std::mem::take(&mut state.dirty) {
                return true;
            }
            state.file.clone()
        };
        let written = if file.is_empty() {
            UnsentFile::remove(dir).map_err(|e| e.to_string())
        } else {
            file.encode()
                .map_err(|e| e.to_string())
                .and_then(|plain| {
                    let plain = secrecy::zeroize::Zeroizing::new(plain);
                    self.key
                        .seal(&self.context, &plain)
                        .map_err(|e| e.to_string())
                })
                .and_then(|sealed| {
                    prepare_dir(dir)?;
                    write_atomic(&UnsentFile::path_in(dir), &sealed).map_err(|e| e.to_string())
                })
        };
        if let Err(error) = written {
            tracing::warn!(%error, "unsent messages were not saved");
            self.state().dirty = true;
            return false;
        }
        true
    }
}

impl UnsentSink for Shared {
    fn save(&self, sends: Vec<StoredSend>) {
        let mut state = self.state();
        state.file.sends = sends.iter().map(to_file).collect();
        state.dirty = true;
        drop(state);
        self.changed.notify_one();
    }
}

async fn write_behind(shared: Arc<Shared>, stop: CancellationToken) {
    let work = async {
        loop {
            shared.changed.notified().await;
            tokio::time::sleep(SAVE_DELAY).await;
            while !shared.save().await {
                tokio::time::sleep(RETRY_DELAY).await;
            }
        }
    };
    // Cancel safety: a save already handed to the blocking pool finishes on
    // its own, and `finish` writes whatever is still not on disk.
    stop.run_until_cancelled(work).await;
}

/// Reads the file in `dir`. One that does not open (another key, damage, a
/// newer client) is moved aside. Blocking.
fn read(dir: &Path, key: &FileKey, context: &[u8]) -> UnsentFile {
    let sealed = match UnsentFile::read_sealed(dir) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return UnsentFile::default(),
        Err(error) => {
            tracing::warn!(%error, "unsent messages could not be read");
            UnsentFile::set_aside(dir);
            return UnsentFile::default();
        }
    };
    let opened = key
        .open(context, &sealed)
        .map_err(|e| e.to_string())
        .and_then(|plain| UnsentFile::decode(&plain).map_err(|e| e.to_string()));
    opened.unwrap_or_else(|error| {
        tracing::warn!(%error, "unsent messages could not be read; the file was moved aside");
        UnsentFile::set_aside(dir);
        UnsentFile::default()
    })
}

/// The account's sealing key, made on first use. A stored key that cannot
/// be read is replaced: it opens nothing.
async fn load_key(keychain: &Keychain, user: UserId, host: &str) -> Result<FileKey, &'static str> {
    let account = KeychainAccount::new(AccountKind::OutboxKey, user, host)
        .map_err(|_| "the account name was refused")?;
    let stored = keychain
        .get(&account)
        .await
        .map_err(|_| "the keychain could not be read")?;
    if let Some(key) = stored.and_then(|t| FileKey::from_text(t.expose_secret()).ok()) {
        return Ok(key);
    }
    let key = FileKey::generate().map_err(|_| "no key could be made")?;
    let text = SecretString::from(key.to_text().as_str());
    keychain
        .set(&account, text)
        .await
        .map_err(|_| "the keychain did not keep the key")?;
    Ok(key)
}

fn to_file(s: &StoredSend) -> UnsentSend {
    UnsentSend {
        id: s.id.to_string(),
        channel: s.channel.get(),
        content: s.content.to_string(),
        reply_to: s.reply.map(|r| r.id.get()),
        reply_ping: s.reply.is_some_and(|r| r.ping),
    }
}

fn from_file(s: &UnsentSend) -> Option<StoredSend> {
    Some(StoredSend {
        id: ClientMessageId::parse(&s.id).ok()?,
        channel: ChannelId::new(s.channel)?,
        content: Arc::from(s.content.as_str()),
        reply: s.reply_to.and_then(MessageId::new).map(|id| ReplyTo {
            id,
            ping: s.reply_ping,
        }),
    })
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::path::PathBuf;

    use owncord_persist::AppPaths;
    use owncord_platform::keychain::KeyringBackend;

    use super::*;

    const HOST: &str = "chat.example.org";

    /// A scratch folder under the OS temp directory, removed on drop
    /// (`tempfile` is owncord-persist's alone, check-deps).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            Self(std::env::temp_dir().join(format!("oc-unsent-{name}-{}", std::process::id())))
        }

        fn folder(&self) -> WarmFile {
            WarmFile::for_account(&AppPaths::from_root(&self.0), HOST, user())
                .unwrap()
                .0
        }

        fn file(&self) -> PathBuf {
            let dirs = WarmFile::for_account(&AppPaths::from_root(&self.0), HOST, user())
                .unwrap()
                .1;
            UnsentFile::path_in(&dirs[0])
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn user() -> UserId {
        UserId::new(7).unwrap()
    }

    fn keychain() -> Keychain {
        Keychain::new(Arc::new(KeyringBackend::in_memory().unwrap()))
    }

    async fn open(s: &Scratch, k: &Keychain) -> UnsentStore {
        UnsentStore::open(s.folder(), k, user(), HOST)
            .await
            .unwrap()
    }

    fn send(text: &str) -> StoredSend {
        StoredSend {
            id: ClientMessageId::new(1_800_000_000_000, [3; 16]).unwrap(),
            channel: ChannelId::new(5).unwrap(),
            content: Arc::from(text),
            reply: Some(ReplyTo {
                id: MessageId::new(9).unwrap(),
                ping: true,
            }),
        }
    }

    #[tokio::test]
    async fn unsent_messages_come_back_and_the_file_goes_when_none_are_left() {
        let (dir, k) = (Scratch::new("back"), keychain());
        let first = open(&dir, &k).await;
        assert!(first.for_session().seed.is_empty());
        first.for_session().sink.save(vec![send("secret plan")]);
        first.finish().await;
        let disk = std::fs::read(dir.file()).unwrap();
        assert!(!disk.windows(6).any(|w| w == b"secret"), "sealed");

        let second = open(&dir, &k).await;
        assert_eq!(second.for_session().seed, [send("secret plan")]);
        second.for_session().sink.save(Vec::new());
        second.finish().await;
        assert!(!dir.file().exists());
    }

    /// Another key (a keychain that was reset) opens nothing: the file is
    /// moved aside and the next one is written under the new key.
    #[tokio::test]
    async fn a_file_that_does_not_open_is_moved_aside() {
        let dir = Scratch::new("aside");
        let first = open(&dir, &keychain()).await;
        first.for_session().sink.save(vec![send("old")]);
        first.finish().await;

        let second = open(&dir, &keychain()).await;
        assert!(second.for_session().seed.is_empty());
        assert!(!dir.file().exists());
        assert!(
            dir.file()
                .with_file_name(owncord_persist::unsent::UNSENT_SET_ASIDE)
                .exists()
        );
    }

    /// The write behind runs without waiting for the end of the session, and
    /// a closed folder (sign-out) takes no late write.
    #[tokio::test]
    async fn changes_are_written_behind_until_the_folder_closes() {
        let (dir, k) = (Scratch::new("behind"), keychain());
        let folder = dir.folder();
        let store = UnsentStore::open(folder.clone(), &k, user(), HOST)
            .await
            .unwrap();
        store.for_session().sink.save(vec![send("one")]);
        for _ in 0..200 {
            if dir.file().exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(dir.file().exists());

        std::fs::remove_file(dir.file()).unwrap();
        folder.close();
        store.for_session().sink.save(vec![send("late")]);
        store.finish().await;
        assert!(!dir.file().exists());
    }
}
