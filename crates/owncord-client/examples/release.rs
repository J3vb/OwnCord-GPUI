//! Makes, checks and tries out a release (D-366). Used by the release
//! workflows; it never sees a secret key.
//!
//! ```text
//! release has-key
//! release announce <folder> --version 1.2.3 --changelog <file> [--percent 10] [--days 180] [--min-supported 1.1.0]
//! release check-packages <folder> --version 1.2.3 [--key <public key>]
//! release check-channel  <folder> [--key <public key>]
//! release rehearse <folder> --key <public key> --from 1.1.0 [--appimage <file>]
//! ```

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::main] expands to Runtime::block_on"
)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use owncord_client::updater::Version;
use owncord_client::updater::release::{self, Announcement, InstallKind, Problem};

#[tokio::main]
async fn main() -> Result<(), Problem> {
    let mut args = std::env::args().skip(1);
    let what = args.next().ok_or("what should it do?")?;
    if what == "has-key" {
        return release::keys(None).map(drop);
    }
    let folder = args.next().ok_or("which folder?")?;
    let folder = Path::new(&folder);
    let mut given = HashMap::new();
    while let Some(name) = args.next() {
        let value = args.next().ok_or_else(|| format!("{name} needs a value"))?;
        given.insert(name, value);
    }
    let version = |name: &str| -> Result<Version, Problem> {
        let text = given
            .get(name)
            .ok_or_else(|| format!("{name} is missing"))?;
        Ok(Version::parse(text)?)
    };
    let number = |name: &str, or: u32| given.get(name).map_or(Ok(or), |n| n.parse());
    let key = given.get("--key").map(String::as_str);
    match what.as_str() {
        "announce" => {
            let min = given.contains_key("--min-supported");
            let what = Announcement {
                version: version("--version")?,
                percent: number("--percent", 100)?.try_into()?,
                days: number("--days", 180)?,
                changelog: std::fs::read_to_string(
                    given.get("--changelog").ok_or("--changelog is missing")?,
                )?,
                min_supported: min.then(|| version("--min-supported")).transpose()?,
            };
            release::announce(folder, &what)?;
        }
        "check-packages" => {
            release::check_packages(folder, &version("--version")?, &release::keys(key)?)?;
        }
        "check-channel" => release::check_channel(folder, &release::keys(key)?).await?,
        "rehearse" => {
            let install = match given.get("--appimage") {
                Some(file) => InstallKind::AppImage(PathBuf::from(file)),
                None => InstallKind::WindowsInstaller,
            };
            let keys = release::keys(Some(key.ok_or("a rehearsal has its own key")?))?;
            let ready = release::rehearse(folder, keys, version("--from")?, install).await?;
            ready.install()?;
        }
        other => return Err(format!("{other} is not something this does").into()),
    }
    Ok(())
}
