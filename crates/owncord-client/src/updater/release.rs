//! What makes and tries out a release (D-366), with the code that will check
//! it: only for `examples/release.rs`, never in the app.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::manifest::{Rollout, hex};
use super::{
    APPIMAGE, Arc, BoxFuture, CHANNEL, Duration, Manifest, PROTOCOL_EPOCH, Package, PublicKey,
    ReadyUpdate, SIGNATURE_END, Setup, Timestamp, UpdateFeed, UpdateFetchError, UpdatePieces,
    Updater, Verdict, Version, WINDOWS, WINDOWS_ARM, keys, manifest,
};

pub use owncord_platform::install::InstallKind;

/// A package of a release: its target and the end of its file's name.
const PACKAGES: &[(&str, &str)] = &[
    (WINDOWS, "-x64-setup.exe"),
    (WINDOWS_ARM, "-arm64-setup.exe"),
    (APPIMAGE, "-x86_64.AppImage"),
];
/// Signed as the others, but the updater leaves it to the system.
const DEB: (&str, &str) = ("linux-x86_64-deb", "_amd64.deb");

const RELEASES: &str = "https://github.com/J3vb/OwnCord-GPUI/releases";
const MANIFEST: &str = "update-manifest.json";
/// The longest notes: the manifest around them stays far below what the app
/// reads.
const MAX_NOTES_BYTES: usize = 64 * 1024;

/// What went wrong, for the person at the terminal.
pub type Problem = Box<dyn std::error::Error + Send + Sync>;

/// How a release is announced.
#[derive(Debug)]
pub struct Announcement {
    /// The version; the packages are in the folder already.
    pub version: Version,
    /// How many installs hear of it by themselves, 0 to 100.
    pub percent: u8,
    /// How many days the announcement holds.
    pub days: u32,
    /// Versions older than this one must update.
    pub min_supported: Option<Version>,
    /// The text of `CHANGELOG.md`: its section of this version goes along.
    pub changelog: String,
}

/// Writes the manifest of the packages in `folder` there.
///
/// # Errors
///
/// When a package is missing, a number is out of range, or a file cannot be
/// read or written.
pub fn announce(folder: &Path, what: &Announcement) -> Result<(), Problem> {
    let now = Timestamp::from_second(Timestamp::now().as_second())?;
    let version = &what.version;
    if what.percent > 100 {
        return Err("a percentage goes up to 100".into());
    }
    if !(1..=366).contains(&what.days) {
        return Err("an offer holds 1 to 366 days".into());
    }
    let notes = notes(&what.changelog, version);
    if notes.is_empty() || notes.len() > MAX_NOTES_BYTES {
        return Err(
            format!("the notes of v{version} have to be 1 to {MAX_NOTES_BYTES} bytes").into(),
        );
    }
    let mut platforms = std::collections::BTreeMap::new();
    for (target, end) in PACKAGES {
        let path = package(folder, version, end)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (size, sha256) = measure(&path)?;
        let url = format!("{RELEASES}/download/v{version}/{name}");
        platforms.insert((*target).to_owned(), Package { url, size, sha256 });
    }
    let manifest = Manifest {
        channel: CHANNEL.to_owned(),
        version: version.clone(),
        // The time goes up by itself, and nobody has to remember a number.
        sequence: u64::try_from(now.as_second())?,
        expires: now + jiff::SignedDuration::from_hours(i64::from(what.days) * 24),
        min_supported_version: what.min_supported.clone(),
        protocol_epoch: PROTOCOL_EPOCH,
        rollout: Rollout {
            percent: what.percent,
            // Not the same installs first each time.
            salt: version.to_string(),
        },
        notes_url: format!("{RELEASES}/tag/v{version}"),
        notes,
        platforms,
    };
    let mut json = serde_json::to_value(&manifest)?;
    if let serde_json::Value::Object(fields) = &mut json {
        fields.insert("schema".to_owned(), manifest::SCHEMA.into());
    }
    std::fs::write(folder.join(MANIFEST), serde_json::to_vec_pretty(&json)?)?;
    Ok(())
}

/// The section of `version` in `changelog`, without its heading.
fn notes(changelog: &str, version: &Version) -> String {
    let title = format!("## v{version}");
    let section: Vec<_> = (changelog.lines())
        .skip_while(|line| *line != title)
        .skip(1)
        .take_while(|line| !line.starts_with("## "))
        .collect();
    section.join("\n").trim().to_owned()
}

/// The keys of the app, or the one given for a rehearsal.
///
/// # Errors
///
/// When there is none, or it is not a key.
pub fn keys(rehearsal: Option<&str>) -> Result<Vec<PublicKey>, Problem> {
    let keys = match rehearsal {
        Some(key) => vec![PublicKey::from_base64(key)?],
        None => keys::release_keys(),
    };
    if keys.is_empty() {
        return Err("updater/keys.rs has no release key yet".into());
    }
    Ok(keys)
}

/// Checks the signatures of all packages in `folder`, and that each is made
/// for its own system.
///
/// # Errors
///
/// When one does not hold.
pub fn check_packages(folder: &Path, version: &Version, keys: &[PublicKey]) -> Result<(), Problem> {
    for (target, end) in PACKAGES.iter().chain([&DEB]) {
        let path = package(folder, version, end)?;
        let (size, sha256) = measure(&path)?;
        let measured = Package {
            url: String::new(),
            size,
            sha256,
        };
        let signature = std::fs::read(signature_of(&path))?;
        measured.check(File::open(&path)?, &signature, keys, version, target)?;
    }
    Ok(())
}

/// Updates as the app of version `from` would, with the release channel in
/// `folder`: `install` is the copy that is replaced.
///
/// # Errors
///
/// When the app would not take the update, with its reason.
pub async fn rehearse(
    folder: &Path,
    keys: Vec<PublicKey>,
    from: Version,
    install: InstallKind,
) -> Result<ReadyUpdate, Problem> {
    let work = std::env::temp_dir().join(format!("owncord-rehearsal-{}", std::process::id()));
    std::fs::create_dir_all(&work)?;
    let setup = Setup {
        keys,
        version: from,
        epoch: PROTOCOL_EPOCH,
        install,
        state: work.join("update_state.json"),
        folder: work.join("updates"),
        ask_again: Duration::ZERO,
    };
    let updater = Updater::with(setup, Arc::new(Folder(folder.to_owned())));
    let Verdict::Offer(offer) = updater.check(&[], true).await? else {
        return Err("the app is offered nothing".into());
    };
    Ok(updater.download(&offer, Arc::default()).await?)
}

/// Checks a whole channel in `folder` the way every kind of install does,
/// and installs nothing.
///
/// # Errors
///
/// As [`rehearse`].
pub async fn check_channel(folder: &Path, keys: &[PublicKey]) -> Result<(), Problem> {
    let image = std::env::temp_dir().join(format!("owncord-check-{}", std::process::id()));
    for install in [InstallKind::WindowsInstaller, InstallKind::AppImage(image)] {
        rehearse(folder, keys.to_vec(), Version::new(0, 0, 0), install).await?;
    }
    Ok(())
}

/// The release channel in a folder: every address is the file of that name.
struct Folder(PathBuf);

impl Folder {
    fn file(&self, url: &str) -> Result<File, UpdateFetchError> {
        let name = url.rsplit('/').next().unwrap_or_default();
        File::open(self.0.join(name)).map_err(|_| UpdateFetchError::Status(404))
    }
}

impl UpdateFeed for Folder {
    fn small(&self, url: String, cap: u64) -> BoxFuture<'_, Result<Vec<u8>, UpdateFetchError>> {
        Box::pin(async move {
            let mut bytes = Vec::new();
            let read = self.file(&url)?.take(cap + 1).read_to_end(&mut bytes);
            match read {
                Ok(n) if u64::try_from(n).is_ok_and(|n| n <= cap) => Ok(bytes),
                Ok(_) => Err(UpdateFetchError::TooLarge),
                Err(_) => Err(UpdateFetchError::Unreachable),
            }
        })
    }

    fn open(
        &self,
        url: String,
        _: u64,
    ) -> BoxFuture<'_, Result<Box<dyn UpdatePieces>, UpdateFetchError>> {
        Box::pin(async move { Ok(Box::new(self.file(&url)?) as Box<dyn UpdatePieces>) })
    }
}

impl UpdatePieces for File {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, UpdateFetchError>> {
        Box::pin(async move {
            let mut piece = vec![0; 1 << 20];
            let read = self.read(&mut piece);
            let read = read.map_err(|_| UpdateFetchError::Unreachable)?;
            piece.truncate(read);
            Ok((read > 0).then_some(piece))
        })
    }
}

/// The one file in `folder` with the version in its name and this end.
fn package(folder: &Path, version: &Version, end: &str) -> Result<PathBuf, Problem> {
    let separator = if end.starts_with('_') { '_' } else { '-' };
    let path = folder.join(format!("owncord-native{separator}{version}{end}"));
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("{} is missing", path.display()).into())
    }
}

fn signature_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(SIGNATURE_END);
    name.into()
}

fn measure(path: &Path) -> Result<(u64, String), Problem> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let (mut size, mut piece) = (0, vec![0; 1 << 20]);
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            return Ok((size, hex(&hash.finalize())));
        }
        hash.update(piece.get(..read).unwrap_or_default());
        size += u64::try_from(read)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notes_are_the_section_of_that_version() {
        let file = "# Changelog\n\n## v1.1.0\n\nNew.\n\n### Added\n- One\n\n## v1.0.0\n\nFirst.\n";
        let of = |version: &str| notes(file, &Version::parse(version).unwrap());
        assert_eq!(of("1.1.0"), "New.\n\n### Added\n- One");
        assert_eq!(of("1.0.0"), "First.");
        assert_eq!(of("1.0.1"), "");
    }
}
