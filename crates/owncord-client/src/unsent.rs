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
use owncord_persist::{
    PersistError, UnsentDraft, UnsentFile, UnsentGif, UnsentMention, UnsentReply, UnsentSend,
    write_atomic,
};
use owncord_platform::keychain::{AccountKind, Keychain, KeychainAccount};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, UserId};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::Notify;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::gifs::Gif;
use crate::warm::{WarmFile, prepare_dir};

/// How long changes gather before a write.
const SAVE_DELAY: Duration = Duration::from_millis(500);
/// The wait after a failed write.
const RETRY_DELAY: Duration = Duration::from_secs(10);
/// How often a file that cannot be read is tried again, and the wait before
/// each time: another program may hold it for a moment.
const READ_RETRIES: u32 = 3;
const READ_RETRY_DELAY: Duration = Duration::from_millis(250);

/// Most drafts kept; past it the one changed longest ago goes.
const MAX_DRAFTS: usize = 256;
/// Longest draft kept, in bytes.
const MAX_DRAFT_BYTES: usize = 64 * 1024;
/// Most text bytes across all drafts.
const MAX_DRAFTS_BYTES: usize = 1024 * 1024;

/// Text left in a message box, as it is kept across a restart.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SavedDraft {
    /// The text; nothing but whitespace, and no GIF, is no draft.
    pub text: String,
    /// The mentions picked in it: the text shown and the token sent.
    pub mentions: Vec<(String, String)>,
    /// The message it replies to and its author's name.
    pub reply: Option<(ReplyTo, String)>,
    /// The GIF that goes with it.
    pub gif: Option<Gif>,
}

impl std::fmt::Debug for SavedDraft {
    /// Sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedDraft")
            .field("text_len", &self.text.len())
            .field("mentions", &self.mentions.len())
            .field("reply", &self.reply.is_some())
            .field("gif", &self.gif.is_some())
            .finish()
    }
}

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
    /// usable key or the file cannot be read now: nothing is then kept, and
    /// a file already there stays as it is.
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
        let shared = Arc::new(Shared {
            folder,
            key,
            context,
            state: Mutex::default(),
            changed: Notify::new(),
        });
        let mut retries = 0;
        while let Err(error) = shared.load().await? {
            if retries == READ_RETRIES {
                tracing::warn!(%error, "unsent messages could not be read; the file stays as it is and nothing new is kept in this run");
                return None;
            }
            retries += 1;
            tokio::time::sleep(READ_RETRY_DELAY).await;
        }
        let stop = CancellationToken::new();
        // detached: ends with the drop guard; a panic means unsent messages are no longer
        // kept for the next start.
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

    /// The drafts now, for a session that starts.
    pub(crate) fn drafts(&self) -> Vec<(ChannelId, SavedDraft)> {
        self.shared
            .state()
            .file
            .drafts
            .iter()
            .filter_map(|d| Some((ChannelId::new(d.channel)?, draft_from_file(d))))
            .collect()
    }

    /// Keeps `draft` as the draft of `channel`; an empty one, or one too
    /// long to keep, drops it.
    pub(crate) fn set_draft(&self, channel: ChannelId, draft: SavedDraft) {
        let mut state = self.shared.state();
        let drafts = &mut state.file.drafts;
        let had = drafts.len();
        drafts.retain(|d| d.channel != channel.get());
        let empty = draft.text.trim().is_empty() && draft.gif.is_none();
        if empty || draft.text.len() > MAX_DRAFT_BYTES {
            if drafts.len() == had {
                return;
            }
        } else {
            drafts.push(draft_to_file(channel, draft));
            let mut bytes: usize = drafts.iter().map(|d| d.text.len()).sum();
            while drafts.len() > MAX_DRAFTS || bytes > MAX_DRAFTS_BYTES {
                bytes = bytes.saturating_sub(drafts.remove(0).text.len());
            }
        }
        state.dirty = true;
        drop(state);
        self.shared.changed.notify_one();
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

    /// Reads what the last run left. An error when the disk does not give
    /// the file now; `None` when the read did not run.
    async fn load(self: &Arc<Self>) -> Option<Result<(), PersistError>> {
        let this = Arc::clone(self);
        let read = move || {
            let file = (this.folder).while_open(|dir| read(dir, &this.key, &this.context));
            this.state().file = file.transpose()?.unwrap_or_default();
            Ok(())
        };
        tokio::task::spawn_blocking(read).await.ok()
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
/// newer client) is moved aside; one that the disk does not give now is left
/// alone, and that is the error. Blocking.
fn read(dir: &Path, key: &FileKey, context: &[u8]) -> Result<UnsentFile, PersistError> {
    let opened = match UnsentFile::read_sealed(dir) {
        Ok(None) => return Ok(UnsentFile::default()),
        Ok(Some(sealed)) => key
            .open(context, &sealed)
            .map_err(|e| e.to_string())
            .and_then(|plain| UnsentFile::decode(&plain).map_err(|e| e.to_string())),
        Err(e @ PersistError::TooLarge { .. }) => Err(e.to_string()),
        Err(e) => return Err(e),
    };
    Ok(opened.unwrap_or_else(|error| {
        tracing::warn!(%error, "unsent messages could not be read; the file was moved aside");
        UnsentFile::set_aside(dir);
        UnsentFile::default()
    }))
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

fn draft_to_file(channel: ChannelId, d: SavedDraft) -> UnsentDraft {
    UnsentDraft {
        channel: channel.get(),
        text: d.text,
        mentions: d
            .mentions
            .into_iter()
            .map(|(text, token)| UnsentMention { text, token })
            .collect(),
        reply: d.reply.map(|(to, name)| UnsentReply {
            message: to.id.get(),
            name,
            ping: to.ping,
        }),
        gif: d.gif.map(|g| UnsentGif {
            url: g.url.to_string(),
            preview: g.preview.to_string(),
            title: g.title.to_string(),
        }),
    }
}

fn draft_from_file(d: &UnsentDraft) -> SavedDraft {
    SavedDraft {
        text: d.text.clone(),
        mentions: d
            .mentions
            .iter()
            .map(|m| (m.text.clone(), m.token.clone()))
            .collect(),
        reply: d.reply.as_ref().and_then(|r| {
            let to = ReplyTo {
                id: MessageId::new(r.message)?,
                ping: r.ping,
            };
            Some((to, r.name.clone()))
        }),
        gif: (d.gif.as_ref()).and_then(|g| Gif::new(&g.url, &g.preview, &g.title)),
    }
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
#[expect(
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

    #[tokio::test]
    async fn drafts_come_back_with_their_mentions_and_reply() {
        let (dir, k) = (Scratch::new("drafts"), keychain());
        let ch = |n| ChannelId::new(n).unwrap();
        let text = |t: &str| SavedDraft {
            text: t.into(),
            ..SavedDraft::default()
        };
        let full = SavedDraft {
            text: "@ann see you".into(),
            mentions: vec![("@ann".into(), "<@3>".into())],
            reply: Some((
                ReplyTo {
                    id: MessageId::new(9).unwrap(),
                    ping: false,
                },
                "ann".into(),
            )),
            gif: None,
        };
        // A GIF alone is a draft.
        let gif = SavedDraft {
            gif: Gif::new(
                "https://klipy.com/a.gif",
                "https://klipy.com/a-s.gif",
                "wave",
            ),
            ..SavedDraft::default()
        };
        let first = open(&dir, &k).await;
        first.set_draft(ch(1), text("gone"));
        first.set_draft(ch(2), full.clone());
        first.set_draft(ch(4), gif.clone());
        first.set_draft(ch(3), text(&"x".repeat(MAX_DRAFT_BYTES + 1)));
        first.set_draft(ch(1), text(" "));
        first.for_session().sink.save(vec![send("kept too")]);
        first.finish().await;

        let second = open(&dir, &k).await;
        assert!(gif.gif.is_some());
        assert_eq!(second.drafts(), [(ch(2), full.clone()), (ch(4), gif)]);
        assert_eq!(second.for_session().seed.len(), 1);
        for n in 10..(10 + i64::try_from(MAX_DRAFTS).unwrap()) {
            second.set_draft(ch(n), text("x"));
        }
        assert_eq!(second.drafts().len(), MAX_DRAFTS);
        assert_eq!(second.drafts()[0].0, ch(10), "the oldest went");
        assert!(!format!("{full:?}").contains("see you"));
    }

    /// What an earlier build sealed still opens (D-553).
    #[tokio::test]
    async fn the_saved_format_stays() {
        let (dir, k) = (Scratch::new("format"), keychain());
        let file = "data/accounts/\
                    c82e1d8514fd672c796459a8ae22aec223b7602950dafe31b603db851b6e1bfb/7/\
                    outbox.sealed";
        let saved = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/saved");
        std::fs::create_dir_all(dir.0.join(file).parent().unwrap()).unwrap();
        std::fs::copy(saved.join(file), dir.0.join(file)).unwrap();
        let account = KeychainAccount::new(AccountKind::OutboxKey, user(), HOST).unwrap();
        let key = SecretString::from("AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=");
        k.set(&account, key).await.unwrap();

        let drafts = open(&dir, &k).await.drafts();
        assert_eq!(drafts.len(), 1);
        assert_eq!(&*drafts[0].1.text, "half a thought");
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

    /// A folder in the file's place gives the read an error of the disk.
    fn block(dir: &Scratch) -> PathBuf {
        let kept = dir.file().with_extension("kept");
        std::fs::rename(dir.file(), &kept).unwrap();
        std::fs::create_dir(dir.file()).unwrap();
        kept
    }

    fn unblock(dir: &Scratch, kept: &Path) {
        std::fs::remove_dir(dir.file()).unwrap();
        std::fs::rename(kept, dir.file()).unwrap();
    }

    /// Edge case: another program holds the file at start. It is tried again,
    /// and one that stays unreadable is neither moved nor written over.
    #[tokio::test(start_paused = true)]
    async fn a_file_that_cannot_be_read_now_stays() {
        let (dir, k) = (Scratch::new("held"), keychain());
        let first = open(&dir, &k).await;
        first.for_session().sink.save(vec![send("old")]);
        first.finish().await;

        let kept = block(&dir);
        assert!(
            UnsentStore::open(dir.folder(), &k, user(), HOST)
                .await
                .is_none()
        );
        assert!(dir.file().is_dir(), "not moved aside");

        let release = async {
            tokio::time::sleep(READ_RETRY_DELAY / 2).await;
            unblock(&dir, &kept);
        };
        let (again, ()) = tokio::join!(open(&dir, &k), release);
        assert_eq!(again.for_session().seed, [send("old")]);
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
