//! The report the user saves and shares by hand when something is wrong
//! (UI-129, D-354): a zip with the logs, what the app knows about itself, the
//! settings that were changed and how the last run ended. Nothing is sent
//! anywhere. Every text in it goes through [`redact()`] first.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/supportBundle.ts`.

mod redact;

use std::fs::File;
use std::io::{self, Cursor, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use owncord_persist::RollingLog;
use serde_json::{Map, Value, json};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::last_run::LastRun;
use crate::logs::{CLIENT_LOG, LOG_FILES};
use crate::settings::{SettingKind, SettingValue, SettingsStore, registry};
use redact::{Counts, redact};

/// What the report holds of each log: its name, how many files it has and
/// the most bytes of the newest lines.
const LOGS: [(&str, usize, u64); 3] = [
    (CLIENT_LOG, LOG_FILES, 2_500_000),
    ("events", 2, 1_000_000),
    ("libraries", 2, 500_000),
];

const README: &str = "OwnCord report\n\
==============\n\n\
You saved this file yourself; OwnCord sent it nowhere. Share it only with\n\
somebody you ask for help. You can open and read everything in it.\n\n\
about.json      the app, the system, the connections and the voice engine\n\
settings.json   the settings that differ from their default\n\
last-run.json   how the last run ended, when it did not end normally\n\
logs/           the newest lines of the app's logs\n\
manifest.json   what is in this file and what was taken out of it\n\n\
There are no messages, passwords or keys in it. Addresses, sign-in codes and\n\
your user folder are taken out wherever they are recognised, but a log line\n\
can still name your server. Have a look yourself before you share it.\n";

/// What a report is made of.
#[derive(Debug, Clone, Default)]
pub struct ReportParts {
    /// The app's version.
    pub version: &'static str,
    /// What `diagnostics::report` says.
    pub about: String,
    /// What [`changed_settings`] says.
    pub settings: Map<String, Value>,
    /// The last run, when it did not come to its end.
    pub last_run: Option<LastRun>,
    /// The log folder.
    pub logs: Option<PathBuf>,
}

/// The settings that are not at their default. A device only says that one
/// was chosen: its id can hold a name.
#[must_use]
pub fn changed_settings(store: &SettingsStore) -> Map<String, Value> {
    registry::all()
        .iter()
        .filter(|def| store.is_set(def.key))
        .filter_map(|def| {
            let value = store.get(def.key)?;
            let value = match (def.kind, &value) {
                (SettingKind::Device, SettingValue::Text(id)) if !id.is_empty() => {
                    json!("chosen")
                }
                _ => value.to_json(),
            };
            Some((def.key.to_owned(), value))
        })
        .collect()
}

/// Lines of the log to copy, with the same things taken out as in a report.
/// Slow for a long text: not for the UI thread.
#[must_use]
pub fn without_secrets(text: &str) -> String {
    redact(text, home().as_deref()).0
}

/// This user's folder, as a log line writes it.
fn home() -> Option<String> {
    owncord_persist::home_dir().map(|d| d.to_string_lossy().into_owned())
}

/// The name a report made now is saved under.
#[must_use]
pub fn report_name() -> String {
    let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
    format!("owncord-report-{}.zip", now.strftime("%Y-%m-%d-%H%M"))
}

/// Makes the report. Reads the logs and packs a few MB: not for the UI
/// thread.
///
/// # Errors
///
/// When it cannot be packed. A log that cannot be read is named in the
/// report instead.
pub fn build(parts: &ReportParts) -> io::Result<Vec<u8>> {
    pack(parts).inspect_err(|e| tracing::warn!(error = %e, "the report could not be made"))
}

fn pack(parts: &ReportParts) -> io::Result<Vec<u8>> {
    let mut out = Report {
        zip: ZipWriter::new(Cursor::new(Vec::new())),
        home: home(),
        items: Vec::new(),
    };
    out.add("README.txt", README.into(), 0)?;
    out.add("about.json", parts.about.clone(), 0)?;
    let settings = serde_json::to_string_pretty(&parts.settings)?;
    out.add("settings.json", settings, 0)?;
    if let Some(last) = &parts.last_run {
        out.add("last-run.json", serde_json::to_string_pretty(last)?, 0)?;
    }
    for (name, files, most) in LOGS {
        let paths = parts.logs.as_deref();
        let paths = paths.map(|dir| RollingLog::paths(dir, name, files));
        // The newest file first, while there is room.
        let mut room = most;
        for path in paths.unwrap_or_default().iter().rev() {
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            match tail(path, room) {
                Ok((text, left_out)) => {
                    room = room.saturating_sub(text.len() as u64);
                    out.add(&format!("logs/{file}"), text, left_out)?;
                }
                Err(e) => out
                    .items
                    .push(json!({ "file": file, "not_read": e.kind().to_string() })),
            }
        }
    }
    out.finish(parts.version)
}

struct Report {
    zip: ZipWriter<Cursor<Vec<u8>>>,
    home: Option<String>,
    items: Vec<Value>,
}

impl Report {
    fn write(&mut self, name: &str, text: &str) -> io::Result<()> {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        self.zip.start_file(name, options)?;
        self.zip.write_all(text.as_bytes())
    }

    fn add(&mut self, name: &str, text: String, left_out: u64) -> io::Result<()> {
        let (text, taken): (String, Counts) = redact(&text, self.home.as_deref());
        self.write(name, &text)?;
        self.items.push(json!({
            "file": name,
            "bytes": text.len(),
            "older_bytes_left_out": left_out,
            "taken_out": taken,
        }));
        Ok(())
    }

    fn finish(mut self, version: &str) -> io::Result<Vec<u8>> {
        let manifest = serde_json::to_string_pretty(&json!({
            "format": 1,
            "made_at": Timestamp::now().to_string(),
            "version": version,
            "os": std::env::consts::OS,
            "items": self.items,
        }))?;
        self.write("manifest.json", &manifest)?;
        Ok(self.zip.finish()?.into_inner())
    }
}

/// The last lines of `path`, at most `most` bytes, and how many bytes came
/// before them.
fn tail(path: &Path, most: u64) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let skip = file.metadata()?.len().saturating_sub(most);
    file.seek(SeekFrom::Start(skip))?;
    let mut bytes = Vec::new();
    // It may grow while it is read.
    file.take(most).read_to_end(&mut bytes)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if skip > 0 {
        let half = text.find('\n').map_or(text.len(), |at| at + 1);
        text.drain(..half);
        return Ok((text, skip + half as u64));
    }
    Ok((text, 0))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use zip::ZipArchive;

    use super::*;
    use crate::last_run::Ending;

    fn unpack(bytes: Vec<u8>) -> BTreeMap<String, String> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut file = zip.by_index(i).unwrap();
                let mut text = String::new();
                file.read_to_string(&mut text).unwrap();
                (file.name().unwrap().into_owned(), text)
            })
            .collect()
    }

    #[test]
    fn a_report_holds_the_parts_without_what_must_not_leave() {
        let dir = crate::test_support::Scratch::new();
        let logs = dir.path();
        std::fs::write(logs.join("client.1.log"), "older\n").unwrap();
        std::fs::write(
            logs.join("client.log"),
            "dial 192.0.2.7 token=abc123\nworks\n",
        )
        .unwrap();
        std::fs::write(logs.join("events.log"), "{\"at\":1}\n").unwrap();
        std::fs::write(logs.join("other.txt"), "not ours\n").unwrap();
        let stack = "stack: owncord-native+0x1a2b3c4 libstdc++.so.6.0.33+0x29ca7";
        let store = SettingsStore::new();
        let set = |key, value: &str| store.set(key, SettingValue::Text(value.into()));
        set(registry::INPUT_DEVICE, "Headset of Somebody").unwrap();
        set(registry::THEME, "light").unwrap();
        let bytes = build(&ReportParts {
            version: "1.2.3",
            about: "{\"app\":1}".into(),
            settings: changed_settings(&store),
            last_run: Some(LastRun {
                version: "1.2.2".into(),
                started_ms: 1,
                seen_ms: 2,
                memory_mib: None,
                ending: Ending::OutOfMemory,
                found: vec!["open /home/someone/x".into(), stack.into()],
            }),
            logs: Some(logs.to_owned()),
        });
        let files = unpack(bytes.unwrap());
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "README.txt",
                "about.json",
                "last-run.json",
                "logs/client.1.log",
                "logs/client.log",
                "logs/events.log",
                "manifest.json",
                "settings.json"
            ]
        );
        assert_eq!(
            files["logs/client.log"],
            "dial [ip] token=[redacted]\nworks\n"
        );
        let settings: Value = serde_json::from_str(&files["settings.json"]).unwrap();
        assert_eq!(
            settings,
            json!({ registry::THEME: "light", registry::INPUT_DEVICE: "chosen" })
        );
        assert!(files["last-run.json"].contains("\"out_of_memory\""));
        assert!(!files["last-run.json"].contains("someone"));
        assert!(files["last-run.json"].contains(stack));
        let manifest: Value = serde_json::from_str(&files["manifest.json"]).unwrap();
        let item = manifest["items"].as_array().unwrap().iter();
        let item = item.clone().find(|i| i["file"] == "logs/client.log");
        assert_eq!(
            item.unwrap()["taken_out"],
            json!({"ipv4": 1, "secret_pair": 1})
        );
    }

    // Edge case: a long log. The newest whole lines stay.
    #[test]
    fn a_long_log_is_cut_at_a_line() {
        let dir = crate::test_support::Scratch::new();
        let path = dir.path().join("x.log");
        std::fs::write(&path, "first line\nsecond\nthird\n").unwrap();
        assert_eq!(tail(&path, 100).unwrap().1, 0);
        assert_eq!(tail(&path, 15).unwrap(), ("second\nthird\n".into(), 11));
        assert_eq!(tail(&path, 0).unwrap(), (String::new(), 24));
        assert!(tail(&dir.path().join("none.log"), 5).is_err());
        // No folder and no logs is still a report.
        assert!(build(&ReportParts::default()).is_ok());
    }
}
