//! The checks of the updater against a release channel in memory, signed
//! with keys made for each test.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex as StdMutex;

use minisign::{KeyAlgorithm, KeyPair};
use sha2::{Digest as _, Sha256};

use super::*;

const PACKAGE_URL: &str = "https://github.com/J3vb/OwnCord-GPUI/releases/download/v1.2.0/app";
const TARGET: &str = "linux-x86_64-appimage";

/// Of the kind that signs the releases (D-593).
fn key() -> KeyPair {
    KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap()
}

fn public(pair: &KeyPair) -> PublicKey {
    PublicKey::from_base64(&pair.pk.to_base64()).unwrap()
}

fn sign(pair: &KeyPair, bytes: &[u8], comment: &str) -> Vec<u8> {
    minisign::sign(Some(&pair.pk), &pair.sk, bytes, Some(comment), None)
        .unwrap()
        .to_string()
        .into_bytes()
}

/// The files of a channel by address.
#[derive(Default)]
struct Channel {
    files: StdMutex<HashMap<String, Vec<u8>>>,
    /// A signature handed out once in the place of the manifest's own.
    stale: StdMutex<Option<Vec<u8>>>,
}

impl Channel {
    fn put(&self, url: &str, bytes: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(url.into(), bytes.into());
    }

    fn get(&self, url: &str, cap: u64) -> Result<Vec<u8>, UpdateFetchError> {
        if url.starts_with(MANIFEST_URL)
            && url.ends_with(SIGNATURE_END)
            && let Some(stale) = self.stale.lock().unwrap().take()
        {
            return Ok(stale);
        }
        let files = self.files.lock().unwrap();
        let file = files.get(url).ok_or(UpdateFetchError::Status(404))?;
        if u64::try_from(file.len()).unwrap() > cap {
            return Err(UpdateFetchError::TooLarge);
        }
        Ok(file.clone())
    }
}

struct Chunks(std::vec::IntoIter<Vec<u8>>);

impl UpdatePieces for Chunks {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, UpdateFetchError>> {
        let next = self.0.next();
        // An empty piece stands for a connection that broke.
        Box::pin(async move {
            match next {
                Some(piece) if piece.is_empty() => Err(UpdateFetchError::Unreachable),
                piece => Ok(piece),
            }
        })
    }
}

impl UpdateFeed for Channel {
    fn small(&self, url: String, cap: u64) -> BoxFuture<'_, Result<Vec<u8>, UpdateFetchError>> {
        Box::pin(async move { self.get(&url, cap) })
    }

    fn open(
        &self,
        url: String,
        cap: u64,
    ) -> BoxFuture<'_, Result<Box<dyn UpdatePieces>, UpdateFetchError>> {
        Box::pin(async move {
            let file = self.get(&url, cap)?;
            let mut pieces: Vec<Vec<u8>> = file.chunks(3).map(<[u8]>::to_vec).collect();
            if file.starts_with(b"cut") {
                pieces.push(Vec::new());
            }
            Ok(Box::new(Chunks(pieces.into_iter())) as Box<dyn UpdatePieces>)
        })
    }
}

/// An AppImage of version 1.0.0 in its own folder, and the channel it asks.
struct Pc {
    dir: PathBuf,
    channel: Arc<Channel>,
    key: KeyPair,
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const NEW: &[u8] = b"the new version";

impl Pc {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("oc-updater-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app"), "the old version").unwrap();
        let pc = Self {
            dir,
            channel: Arc::default(),
            key: key(),
        };
        pc.publish(&pc.manifest("1.2.0", 7));
        pc.publish_package(NEW, "1.2.0", TARGET);
        pc
    }

    fn manifest(&self, version: &str, sequence: u64) -> serde_json::Value {
        serde_json::json!({
            "schema": 1,
            "channel": "stable",
            "version": version,
            "sequence": sequence,
            "pub_date": "2027-02-01T00:00:00Z",
            "expires": "2027-03-01T00:00:00Z",
            "protocol_epoch": 2,
            "notes_url": "https://github.com/J3vb/OwnCord-GPUI/releases/tag/v1.2.0",
            "platforms": { TARGET: {
                "url": PACKAGE_URL,
                "size": NEW.len(),
                "sha256": manifest::hex(&Sha256::digest(NEW)),
            } },
        })
    }

    /// Signs `value` as a release job would and puts it in the channel.
    fn publish(&self, value: &serde_json::Value) {
        self.publish_with(&self.key, value, &comment_of(value));
    }

    fn publish_with(&self, key: &KeyPair, value: &serde_json::Value, comment: &str) {
        let bytes = serde_json::to_vec(value).unwrap();
        let signature = sign(key, &bytes, comment);
        self.channel.put(MANIFEST_URL, bytes);
        self.channel
            .put(&format!("{MANIFEST_URL}.minisig"), signature);
    }

    fn publish_package(&self, bytes: &[u8], version: &str, target: &str) {
        let version = Version::parse(version).unwrap();
        let comment = manifest::package_comment(&version, target);
        self.channel.put(PACKAGE_URL, bytes);
        self.channel.put(
            &format!("{PACKAGE_URL}.minisig"),
            sign(&self.key, bytes, &comment),
        );
    }

    fn updater(&self) -> Updater {
        self.updater_with(vec![public(&self.key)])
    }

    fn updater_with(&self, keys: Vec<PublicKey>) -> Updater {
        let setup = Setup {
            keys,
            version: Version::new(1, 0, 0),
            epoch: 2,
            install: InstallKind::AppImage(self.dir.join("app")),
            state: self.state(),
            folder: self.dir.join("updates"),
            ask_again: Duration::ZERO,
        };
        Updater::with(setup, self.channel.clone())
    }

    fn state(&self) -> PathBuf {
        self.dir.join("update_state.json")
    }

    async fn check(&self) -> Result<Verdict, UpdateError> {
        check(&self.updater()).await
    }

    async fn offer(&self) -> Offer {
        match self.check().await {
            Ok(Verdict::Offer(offer)) => offer,
            other => panic!("no offer: {other:?}"),
        }
    }

    async fn download(&self, offer: &Offer) -> Result<ReadyUpdate, UpdateError> {
        let updater = self.updater();
        updater.download_at(offer, Arc::default(), today()).await
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn comment_of(value: &serde_json::Value) -> String {
    let text = |key: &str| value[key].as_str().unwrap().to_owned();
    format!(
        "owncord-native manifest channel={} version={} sequence={} expires={}",
        text("channel"),
        text("version"),
        value["sequence"],
        text("expires"),
    )
}

fn today() -> Timestamp {
    "2027-02-10T00:00:00Z".parse().unwrap()
}

async fn check(updater: &Updater) -> Result<Verdict, UpdateError> {
    updater.check_at(&[], true, today()).await
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[tokio::test]
async fn a_signed_newer_release_is_offered_checked_and_put_in_place() {
    let pc = Pc::new("whole");
    let offer = pc.offer().await;
    assert_eq!(offer.version, Version::new(1, 2, 0));
    let progress = Arc::new(AtomicU64::new(0));
    let ready = pc
        .updater()
        .download_at(&offer, progress.clone(), today())
        .await
        .unwrap();
    assert_eq!(progress.load(Ordering::Relaxed), 15);
    assert_eq!(read(&pc.dir.join("app")), b"the old version");
    if cfg!(unix) {
        ready.install().unwrap();
        assert_eq!(read(&pc.dir.join("app")), NEW);
        assert_eq!(read(&pc.dir.join("app.old")), b"the old version");
        assert_eq!(pc.files(), ["app", "app.old", "update_state.json"]);
    }
}

#[tokio::test]
async fn one_changed_byte_makes_the_manifest_worthless() {
    let pc = Pc::new("manifest-bytes");
    let good = pc.channel.get(MANIFEST_URL, u64::MAX).unwrap();
    for at in [0, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        pc.channel.put(MANIFEST_URL, bad);
        assert_eq!(pc.check().await, Err(UpdateError::NotSigned), "byte {at}");
    }
    pc.channel.put(MANIFEST_URL, good);
    for (what, signature) in [
        ("none", ""),
        ("text", "not a signature"),
        ("half", "untrusted comment: x\nRWQ"),
    ] {
        pc.channel
            .put(&format!("{MANIFEST_URL}.minisig"), signature);
        assert_eq!(pc.check().await, Err(UpdateError::NotSigned), "{what}");
    }
    let state = DocFile::<UpdateStateFile>::load(&pc.dir.join("update_state.json")).unwrap();
    assert!(state.value.channels.is_empty(), "nothing was remembered");
}

#[tokio::test]
async fn only_a_key_from_the_list_signs_and_the_list_can_hold_two() {
    let pc = Pc::new("keys");
    let value = pc.manifest("1.2.0", 7);
    let next = key();
    pc.publish_with(&next, &value, &comment_of(&value));
    assert_eq!(pc.check().await, Err(UpdateError::NotSigned));
    let both = pc.updater_with(vec![public(&pc.key), public(&next)]);
    assert!(matches!(check(&both).await, Ok(Verdict::Offer(_))));
    let none = pc.updater_with(Vec::new());
    assert_eq!(check(&none).await, Err(UpdateError::NotSigned));
}

#[tokio::test]
async fn a_signature_made_for_something_else_is_refused() {
    let pc = Pc::new("comments");
    let value = pc.manifest("1.2.0", 7);
    for comment in [
        comment_of(&pc.manifest("1.2.0", 8)),
        comment_of(&pc.manifest("1.3.0", 7)),
        manifest::package_comment(&Version::new(1, 2, 0), TARGET),
        String::new(),
    ] {
        pc.publish_with(&pc.key, &value, &comment);
        assert_eq!(pc.check().await, Err(UpdateError::NotSigned), "{comment}");
    }
    pc.publish(&value);
    let offer = pc.offer().await;
    // The right bytes, signed as another version's or another system's.
    for (version, target) in [("1.1.0", TARGET), ("1.2.0", "windows-x86_64-nsis")] {
        pc.publish_package(NEW, version, target);
        let got = pc.download(&offer).await;
        assert_eq!(got.unwrap_err(), UpdateError::NotSigned, "{version}");
    }
}

#[tokio::test]
async fn an_older_manifest_is_refused_after_a_newer_one_was_seen() {
    let pc = Pc::new("sequence");
    pc.offer().await;
    pc.publish(&pc.manifest("1.3.0", 6));
    assert_eq!(pc.check().await, Err(UpdateError::Replayed));
    // The same one again is fine, and so is a later one that says less.
    pc.publish(&pc.manifest("1.2.0", 7));
    assert!(matches!(pc.check().await, Ok(Verdict::Offer(_))));
    pc.publish(&pc.manifest("1.0.0", 9));
    assert_eq!(pc.check().await, Ok(Verdict::UpToDate));
    pc.publish(&pc.manifest("1.2.0", 8));
    assert_eq!(pc.check().await, Err(UpdateError::Replayed));
}

#[tokio::test]
async fn an_expired_manifest_says_nothing() {
    let pc = Pc::new("expired");
    let late = "2027-03-01T00:00:01Z".parse().unwrap();
    let got = pc.updater().check_at(&[], true, late).await;
    assert_eq!(got, Err(UpdateError::Expired));
    assert_eq!(pc.files(), ["app"]);
}

#[tokio::test]
async fn no_answer_past_the_end_date_of_the_last_one_is_said_as_such() {
    let pc = Pc::new("silent");
    let offer = pc.offer().await;
    pc.channel.files.lock().unwrap().clear();
    let late = "2027-03-01T00:00:01Z".parse().unwrap();
    let updater = pc.updater();
    assert_eq!(check(&updater).await, Err(UpdateError::Network));
    let got = updater.check_at(&[], true, late).await;
    assert_eq!(got, Err(UpdateError::Expired));
    // An offer kept open that long is not installed either.
    let got = updater.download_at(&offer, Arc::default(), late).await;
    assert_eq!(got.unwrap_err(), UpdateError::Expired);
}

#[tokio::test]
async fn a_wrong_answer_past_the_end_date_of_the_last_one_is_said_as_such() {
    let pc = Pc::new("wrong");
    pc.offer().await;
    pc.publish(&pc.manifest("1.2.0", 6));
    let late = "2027-03-01T00:00:01Z".parse().unwrap();
    let updater = pc.updater();
    assert_eq!(check(&updater).await, Err(UpdateError::Replayed));
    let got = updater.check_at(&[], true, late).await;
    assert_eq!(got, Err(UpdateError::Expired));
    for file in pc.channel.files.lock().unwrap().values_mut() {
        *file = b"something else".to_vec();
    }
    assert_eq!(check(&updater).await, Err(UpdateError::NotSigned));
    let got = updater.check_at(&[], true, late).await;
    assert_eq!(got, Err(UpdateError::Expired));
}

#[tokio::test]
async fn an_install_that_never_had_an_answer_says_so_after_a_month() {
    let pc = Pc::new("never");
    pc.channel.files.lock().unwrap().clear();
    let at = |date: &str| date.parse().unwrap();
    let updater = pc.updater();
    let first = updater.check_at(&[], false, at("2026-12-01T00:00:00Z"));
    assert_eq!(first.await, Err(UpdateError::Network));
    let soon = updater.check_at(&[], false, at("2026-12-30T00:00:00Z"));
    assert_eq!(soon.await, Err(UpdateError::Network));
    let late = updater.check_at(&[], false, at("2026-12-31T00:00:00Z"));
    assert_eq!(late.await, Err(UpdateError::Expired));
}

#[tokio::test]
async fn a_pair_caught_between_two_uploads_is_asked_for_again() {
    let pc = Pc::new("between");
    let old = pc
        .channel
        .get(&format!("{MANIFEST_URL}.minisig"), u64::MAX)
        .unwrap();
    pc.publish(&pc.manifest("1.3.0", 8));
    // The signature of before once, then the right one.
    pc.channel.stale.lock().unwrap().replace(old);
    assert_eq!(pc.offer().await.version, Version::new(1, 3, 0));
}

#[tokio::test]
async fn the_end_date_in_the_comment_is_written_one_way_only() {
    // What a release job has to write: UTC as Z, no zero fractions.
    let pc = Pc::new("dates");
    for (date, works) in [
        ("2027-03-01T00:00:00Z", true),
        ("2027-03-01T00:00:00+00:00", false),
        ("2027-03-01T00:00:00.000Z", false),
    ] {
        let mut value = pc.manifest("1.2.0", 7);
        value["expires"] = date.into();
        pc.publish(&value);
        assert_eq!(pc.check().await.is_ok(), works, "{date}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_checked_update_keeps_the_next_download_away_until_it_is_in_place() {
    let pc = Pc::new("overlap");
    let offer = pc.offer().await;
    let updater = pc.updater();
    let ready = updater
        .download_at(&offer, Arc::default(), today())
        .await
        .unwrap();
    // Longer than the good one, and other bytes.
    pc.publish_package(b"something else", "1.2.0", TARGET);
    let mut second = Box::pin(updater.download_at(&offer, Arc::default(), today()));
    let early = tokio::time::timeout(Duration::from_millis(50), &mut second).await;
    assert!(early.is_err(), "it waits");
    ready.install().unwrap();
    assert_eq!(second.await.unwrap_err(), UpdateError::Damaged);
    assert_eq!(read(&pc.dir.join("app")), NEW);
}

#[tokio::test]
async fn a_newer_format_or_no_answer_is_not_up_to_date() {
    let pc = Pc::new("format");
    let mut value = pc.manifest("1.2.0", 7);
    value["schema"] = 2.into();
    pc.publish(&value);
    assert_eq!(pc.check().await, Err(UpdateError::Unreadable));
    pc.channel.files.lock().unwrap().clear();
    assert_eq!(pc.check().await, Err(UpdateError::Network));
}

#[tokio::test]
async fn a_damaged_memory_stops_the_updater_and_stays_as_it_is() {
    let pc = Pc::new("state");
    std::fs::write(pc.state(), "{trunc").unwrap();
    assert_eq!(pc.check().await, Err(UpdateError::State));
    assert_eq!(read(&pc.state()), b"{trunc");
    // A folder in its place: read as well as written, neither works.
    std::fs::remove_file(pc.state()).unwrap();
    std::fs::create_dir(pc.state()).unwrap();
    assert_eq!(pc.check().await, Err(UpdateError::State));
}

#[tokio::test]
async fn a_package_that_is_not_the_announced_one_is_removed() {
    let pc = Pc::new("package");
    let offer = pc.offer().await;
    let mut flipped = NEW.to_vec();
    flipped[4] ^= 1;
    for (what, bytes, error) in [
        ("a byte differs", flipped, UpdateError::Damaged),
        ("too short", NEW[1..].to_vec(), UpdateError::Damaged),
        ("too long", [NEW, b"!"].concat(), UpdateError::Damaged),
        ("cut off", b"cut".to_vec(), UpdateError::Network),
    ] {
        // Signed all the same: size and hash must hold by themselves.
        pc.publish_package(&bytes, "1.2.0", TARGET);
        let got = pc.download(&offer).await;
        assert_eq!(got.unwrap_err(), error, "{what}");
        assert_eq!(pc.files(), ["app", "update_state.json"], "{what}");
        assert_eq!(read(&pc.dir.join("app")), b"the old version");
    }
    // The announced bytes with the signature of others.
    pc.publish_package(b"others", "1.2.0", TARGET);
    pc.channel.put(PACKAGE_URL, NEW);
    let got = pc.download(&offer).await;
    assert_eq!(got.unwrap_err(), UpdateError::NotSigned);
}

#[tokio::test]
async fn a_download_starts_over_on_what_a_broken_one_left() {
    let pc = Pc::new("left");
    let offer = pc.offer().await;
    std::fs::write(pc.dir.join("app.new"), "half of something longer").unwrap();
    drop(pc.download(&offer).await.unwrap());
    assert_eq!(read(&pc.dir.join("app.new")), NEW);
}

/// Edge case: the app was killed during a download, or was started by the
/// installer that updated it. Neither file stays; one in use does.
#[tokio::test]
async fn the_file_of_an_earlier_update_goes_at_the_next_check() {
    let pc = Pc::new("leftover");
    std::fs::write(pc.dir.join("app.new"), "half").unwrap();
    let updater = pc.updater();
    let Ok(Verdict::Offer(offer)) = check(&updater).await else {
        panic!("no offer");
    };
    assert_eq!(pc.files(), ["app", "update_state.json"]);
    let ready = updater.download_at(&offer, Arc::default(), today()).await;
    check(&updater).await.unwrap();
    assert_eq!(read(&pc.dir.join("app.new")), NEW, "not put in place yet");
    drop(ready);

    let mut updater = pc.updater();
    updater.setup.install = InstallKind::WindowsInstaller;
    std::fs::create_dir(pc.dir.join("updates")).unwrap();
    std::fs::write(updater.staged(), "the installer").unwrap();
    std::fs::write(pc.dir.join("updates/other"), "not ours").unwrap();
    check(&updater).await.unwrap();
    assert!(!updater.staged().exists());
    assert!(pc.dir.join("updates/other").exists());
    std::fs::remove_file(pc.dir.join("updates/other")).unwrap();
    check(&updater).await.unwrap();
    assert!(!pc.dir.join("updates").exists());
}
