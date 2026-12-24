//! The app's own updater (section 13, UPD-1..6): asks the release channel
//! what is newest, checks it and puts it in place.
//!
//! Nothing that arrives is trusted before its signature is checked with a
//! key built into the app. In order: the manifest's signature, its channel,
//! its end date and that it is not older than one seen before; then that the
//! version is newer and every saved server can talk to it; then the
//! package's size, hash and own signature. Until all of that holds, the only
//! thing written is the downloaded file itself.

mod keys;
mod manifest;
#[cfg(feature = "release-tool")]
pub mod release;
mod verdict;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use jiff::Timestamp;
use minisign_verify::PublicKey;
use owncord_persist::update_state::{SeenManifest, UpdateStateFile};
use owncord_persist::{AppPaths, DocFile, PersistError};
use owncord_platform::install::{self, HeldFile, InstallKind};
use owncord_proto::PROTOCOL_EPOCH;
use owncord_transport::{UpdateDownload, UpdateFetchError, UpdateFetcher};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::{Mutex, OwnedMutexGuard};

use crate::images::BoxFuture;
use manifest::{MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES, Manifest};
use verdict::Install;

pub use manifest::Package;
pub use owncord_persist::third_party_notices;
pub use semver::Version;
pub use verdict::{Offer, ServerEpoch, Verdict};

/// The channel this app follows.
const CHANNEL: &str = "stable";
/// What this app can replace itself with, as a manifest names it.
const WINDOWS: &str = "windows-x86_64-nsis";
const WINDOWS_ARM: &str = "windows-aarch64-nsis";
const APPIMAGE: &str = "linux-x86_64-appimage";
/// Where that channel's newest manifest is; its signature is beside it.
const MANIFEST_URL: &str =
    "https://github.com/J3vb/OwnCord-GPUI/releases/download/updates-stable/update-manifest.json";
/// The end of a signature's address after its file's.
const SIGNATURE_END: &str = ".minisig";
/// The manifest and its signature are two files, replaced one after the
/// other: a pair that does not match is asked for once more after this long.
const ASK_AGAIN: Duration = Duration::from_secs(20);
/// How long an install that never had a good answer waits for one before it
/// says so.
const FIRST_ANSWER: jiff::SignedDuration = jiff::SignedDuration::from_hours(30 * 24);

/// Why a check or an update did not work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UpdateError {
    /// This build has no release key, or nowhere to remember what it saw.
    #[error("this build does not update itself")]
    NotSetUp,
    /// The release server was not reached or answered with an error.
    #[error("the release server could not be asked")]
    Network,
    /// A signature is missing, wrong or made for something else.
    #[error("the update is not signed by us")]
    NotSigned,
    /// The signed manifest is not in a form this version reads.
    #[error("the update information could not be read")]
    Unreadable,
    /// The end date of the newest manifest that can be had has passed (or
    /// this PC's clock is wrong): it is long unknown what is newest.
    #[error("the update information is out of date")]
    Expired,
    /// The manifest is older than one this install has accepted.
    #[error("the update information is older than what was seen before")]
    Replayed,
    /// What the updater remembers cannot be read or written.
    #[error("the updater's own file could not be used")]
    State,
    /// The downloaded file is not the one that was announced.
    #[error("the update arrived damaged")]
    Damaged,
    /// The file could not be written (a full disk, no permission).
    #[error("the update could not be saved")]
    Disk,
    /// The new version could not be put in place; the old one still is.
    #[error("the update could not be installed")]
    Install,
}

impl From<UpdateFetchError> for UpdateError {
    fn from(e: UpdateFetchError) -> Self {
        tracing::info!(error = %e, "an update file did not arrive");
        match e {
            UpdateFetchError::TooLarge => Self::Damaged,
            _ => Self::Network,
        }
    }
}

/// A file of the release channel, read in pieces.
pub trait UpdatePieces: Send {
    /// The next piece, or `None` at the end.
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, UpdateFetchError>>;
}

impl UpdatePieces for UpdateDownload {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, UpdateFetchError>> {
        Box::pin(self.chunk())
    }
}

/// Where the files of the release channel come from.
pub trait UpdateFeed: Send + Sync + 'static {
    /// A small file, whole.
    fn small(&self, url: String, cap: u64) -> BoxFuture<'_, Result<Vec<u8>, UpdateFetchError>>;

    /// A large one, in pieces.
    fn open(
        &self,
        url: String,
        cap: u64,
    ) -> BoxFuture<'_, Result<Box<dyn UpdatePieces>, UpdateFetchError>>;
}

impl UpdateFeed for UpdateFetcher {
    fn small(&self, url: String, cap: u64) -> BoxFuture<'_, Result<Vec<u8>, UpdateFetchError>> {
        Box::pin(async move { Self::small(self, &url, cap).await })
    }

    fn open(
        &self,
        url: String,
        cap: u64,
    ) -> BoxFuture<'_, Result<Box<dyn UpdatePieces>, UpdateFetchError>> {
        Box::pin(async move {
            let download = Self::open(self, &url, cap).await?;
            Ok(Box::new(download) as Box<dyn UpdatePieces>)
        })
    }
}

/// What an [`Updater`] works with.
struct Setup {
    keys: Vec<PublicKey>,
    version: Version,
    epoch: u32,
    install: InstallKind,
    /// The updater's memory (`update_state.json`).
    state: PathBuf,
    /// Where an installer is downloaded to; holds nothing else.
    folder: PathBuf,
    ask_again: Duration,
}

/// Checks for a newer version and installs it.
pub struct Updater {
    setup: Setup,
    feed: Arc<dyn UpdateFeed>,
    /// Held during a check: one at a time reads and raises the sequence.
    checking: Mutex<()>,
    /// Held from the start of a download until the update is installed or
    /// dropped: nothing else writes the file meanwhile.
    fetching: Arc<Mutex<()>>,
}

impl std::fmt::Debug for Updater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Updater")
            .field("version", &self.setup.version)
            .field("install", &self.setup.install)
            .finish_non_exhaustive()
    }
}

/// A checked package, ready to be put in place. It is held until then, so it
/// stays the one that was checked.
#[derive(Debug)]
pub struct ReadyUpdate {
    file: HeldFile,
    install: InstallKind,
    _one: OwnedMutexGuard<()>,
}

impl Updater {
    /// The updater of the running app, version `version`; `None` when this
    /// build has no release key and so never asks for anything.
    #[must_use]
    pub fn of_this_app(version: &str, paths: &AppPaths) -> Option<Self> {
        let keys = keys::release_keys();
        if keys.is_empty() {
            return None;
        }
        let setup = Setup {
            keys,
            version: Version::parse(version).ok()?,
            epoch: PROTOCOL_EPOCH,
            install: install::kind(),
            state: paths.update_state_file(),
            folder: paths.updates_dir(),
            ask_again: ASK_AGAIN,
        };
        Some(Self::with(setup, Arc::new(UpdateFetcher::new()?)))
    }

    fn with(setup: Setup, feed: Arc<dyn UpdateFeed>) -> Self {
        Self {
            setup,
            feed,
            checking: Mutex::default(),
            fetching: Arc::default(),
        }
    }

    /// The target this install can replace itself with.
    fn target(&self) -> Option<&'static str> {
        match self.setup.install {
            InstallKind::WindowsInstaller if cfg!(target_arch = "x86_64") => Some(WINDOWS),
            InstallKind::WindowsInstaller if cfg!(target_arch = "aarch64") => Some(WINDOWS_ARM),
            InstallKind::AppImage(_) if cfg!(target_arch = "x86_64") => Some(APPIMAGE),
            _ => None,
        }
    }

    /// Asks the release channel what is newest. `servers` are the saved
    /// servers; `asked` says that the user did, who then does not wait for a
    /// staged rollout.
    ///
    /// # Errors
    ///
    /// Any [`UpdateError`] up to [`UpdateError::State`]: the channel could
    /// not be asked safely, which says nothing about being up to date.
    pub async fn check(
        &self,
        servers: &[ServerEpoch],
        asked: bool,
    ) -> Result<Verdict, UpdateError> {
        self.check_at(servers, asked, Timestamp::now()).await
    }

    async fn check_at(
        &self,
        servers: &[ServerEpoch],
        asked: bool,
        now: Timestamp,
    ) -> Result<Verdict, UpdateError> {
        let _one = self.checking.lock().await;
        let mut state = self.load_state().await?;
        let seen = state.value.channels.get(CHANNEL).copied();
        let mut manifest = self.manifest().await;
        if matches!(manifest, Err(UpdateError::NotSigned)) {
            tokio::time::sleep(self.setup.ask_again).await;
            manifest = self.manifest().await;
        }
        let sequence = seen.map_or(0, |seen| seen.sequence);
        let accepted =
            manifest.and_then(|m| verdict::accept(&m, CHANNEL, now, sequence).map(|()| m));
        let manifest = match accepted {
            Ok(manifest) => manifest,
            // Whatever is wrong now: there should have been a good answer
            // before.
            Err(UpdateError::Expired) => return Err(UpdateError::Expired),
            Err(e) => {
                let until = match seen {
                    Some(seen) => seen.expires,
                    None => self.first_answer_by(state, now).await?,
                };
                let late = until <= now.as_second();
                return Err(if late { UpdateError::Expired } else { e });
            }
        };

        let known = state.value.install_id.is_some();
        let id = state.value.install_id.get_or_insert_with(new_id).clone();
        if manifest.sequence > sequence || !known {
            let newest = SeenManifest {
                sequence: manifest.sequence,
                expires: manifest.expires.as_second(),
            };
            state.value.channels.insert(CHANNEL.to_owned(), newest);
            state.value.asking_since = None;
            // Before anything is offered: an answer that is not remembered
            // could be followed by an older one.
            blocking(move || state.save().map_err(state_error)).await?;
        }
        let install = Install {
            version: &self.setup.version,
            epoch: self.setup.epoch,
            target: self.target(),
            id: &id,
        };
        Ok(verdict::judge(manifest, &install, servers, asked, now))
    }

    /// Until when this install, which never had a good answer, waits for its
    /// first one. The first check that fails starts the wait.
    async fn first_answer_by(
        &self,
        mut state: DocFile<UpdateStateFile>,
        now: Timestamp,
    ) -> Result<i64, UpdateError> {
        // A clock that was ahead would make the wait longer.
        let since = match state.value.asking_since {
            Some(since) if since <= now.as_second() => since,
            _ => {
                state.value.asking_since = Some(now.as_second());
                blocking(move || state.save().map_err(state_error)).await?;
                now.as_second()
            }
        };
        Ok(since.saturating_add(FIRST_ANSWER.as_secs()))
    }

    /// The channel's manifest, once its signature was checked.
    async fn manifest(&self) -> Result<Manifest, UpdateError> {
        let signature = format!("{MANIFEST_URL}{SIGNATURE_END}");
        let (bytes, signature) = tokio::try_join!(
            self.feed.small(MANIFEST_URL.to_owned(), MAX_MANIFEST_BYTES),
            self.feed.small(signature, MAX_SIGNATURE_BYTES),
        )?;
        Manifest::open(&bytes, &signature, &self.setup.keys)
    }

    async fn load_state(&self) -> Result<DocFile<UpdateStateFile>, UpdateError> {
        let path = self.setup.state.clone();
        blocking(move || UpdateStateFile::load(&path).map_err(state_error)).await
    }

    /// Where the package goes until it is put in place.
    fn staged(&self) -> PathBuf {
        match &self.setup.install {
            // In the same folder, so it takes the other's place in one step.
            InstallKind::AppImage(image) => install::beside(image, ".new"),
            _ => self.setup.folder.join("OwnCordNative-setup.exe"),
        }
    }

    /// Downloads the package of `offer` and checks it, adding the bytes that
    /// arrived to `progress`. Whatever goes wrong, and when the returned
    /// future is dropped, nothing of the app has changed. Waits while a
    /// [`ReadyUpdate`] of before is still there.
    ///
    /// # Errors
    ///
    /// Any [`UpdateError`]; the downloaded file is removed.
    /// [`UpdateError::Expired`]: the offer is too old, check again.
    pub async fn download(
        &self,
        offer: &Offer,
        progress: Arc<AtomicU64>,
    ) -> Result<ReadyUpdate, UpdateError> {
        self.download_at(offer, progress, Timestamp::now()).await
    }

    async fn download_at(
        &self,
        offer: &Offer,
        progress: Arc<AtomicU64>,
        now: Timestamp,
    ) -> Result<ReadyUpdate, UpdateError> {
        let one = Arc::clone(&self.fetching).lock_owned().await;
        if offer.until <= now.as_second() {
            return Err(UpdateError::Expired);
        }
        let (package, target) = offer
            .package
            .clone()
            .zip(self.target())
            .ok_or(UpdateError::NotSetUp)?;
        self.fetch_and_check(offer, package, target, &progress, one)
            .await
    }

    /// `one` keeps the next download waiting, also when this future is
    /// dropped while the file is still checked.
    async fn fetch_and_check(
        &self,
        offer: &Offer,
        package: Package,
        target: &'static str,
        progress: &AtomicU64,
        one: OwnedMutexGuard<()>,
    ) -> Result<ReadyUpdate, UpdateError> {
        let path = self.staged();
        let signature = format!("{}{SIGNATURE_END}", package.url);
        let signature = self.feed.small(signature, MAX_SIGNATURE_BYTES).await?;
        if let Err(e) = self.fetch(&package, &path, progress).await {
            drop(tokio::fs::remove_file(path).await);
            return Err(e);
        }
        let keys = self.setup.keys.clone();
        let version = offer.version.clone();
        let install = self.setup.install.clone();
        blocking(move || {
            let check = || {
                let mut file = HeldFile::open(&path).map_err(disk_error)?;
                let bytes = file.reader().map_err(disk_error)?;
                package.check(bytes, &signature, &keys, &version, target)?;
                Ok(file)
            };
            match check() {
                Ok(file) => Ok(ReadyUpdate {
                    file,
                    install,
                    _one: one,
                }),
                Err(e) => {
                    drop(std::fs::remove_file(&path));
                    Err(e)
                }
            }
        })
        .await
    }

    /// Writes the package to `path`, a new file each time.
    async fn fetch(
        &self,
        package: &Package,
        path: &std::path::Path,
        progress: &AtomicU64,
    ) -> Result<(), UpdateError> {
        if !matches!(self.setup.install, InstallKind::AppImage(_)) {
            // An installer also loads what lies beside it: a new folder, with
            // nothing else in it.
            let folder = &self.setup.folder;
            match tokio::fs::remove_dir_all(folder).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(disk_error(e)),
                _ => {}
            }
            tokio::fs::create_dir_all(folder)
                .await
                .map_err(disk_error)?;
        }
        match tokio::fs::remove_file(path).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(disk_error(e)),
            _ => {}
        }
        // Never through a link someone left there.
        let mut file = tokio::fs::File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .await
            .map_err(disk_error)?;
        let mut pieces = self.feed.open(package.url.clone(), package.size).await?;
        while let Some(piece) = pieces.next().await? {
            file.write_all(&piece).await.map_err(disk_error)?;
            let size = u64::try_from(piece.len()).unwrap_or(u64::MAX);
            progress.fetch_add(size, Ordering::Relaxed);
        }
        file.sync_all().await.map_err(disk_error)?;
        // Closed for sure before it is held: tokio closes it later.
        drop(file.into_std().await);
        Ok(())
    }
}

impl ReadyUpdate {
    /// Puts the new version in place. Quit after this: on Windows the
    /// installer waits for that and starts the new version itself, an
    /// AppImage is started by the caller ([`crate::platform::start_again`]).
    /// Blocking.
    ///
    /// # Errors
    ///
    /// [`UpdateError::Install`]; the app is as it was.
    pub fn install(self) -> Result<(), UpdateError> {
        let done = match &self.install {
            #[cfg(windows)]
            InstallKind::WindowsInstaller => self.file.run_installer(),
            #[cfg(unix)]
            InstallKind::AppImage(image) => self.file.replace_appimage(image),
            _ => return Err(UpdateError::NotSetUp),
        };
        done.map_err(|e| {
            tracing::warn!(error = %e, "the update was not installed");
            UpdateError::Install
        })
    }
}

/// A random id that says nothing about this PC.
fn new_id() -> String {
    format!("{:032x}", fastrand::u128(..))
}

fn state_error(e: PersistError) -> UpdateError {
    tracing::warn!(error = %e, "the updater's file could not be used");
    UpdateError::State
}

fn disk_error(e: std::io::Error) -> UpdateError {
    tracing::warn!(error = %e, "the update could not be saved");
    UpdateError::Disk
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, UpdateError> + Send + 'static,
) -> Result<T, UpdateError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err(UpdateError::Disk))
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests;
