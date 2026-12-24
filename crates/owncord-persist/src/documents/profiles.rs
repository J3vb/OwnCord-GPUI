//! The saved-server document, `<config>/profiles.json` (section 4.9, 11.1).
//!
//! Persistence only: `owncord-client` decides what a saved server is.
//! Holds no secret (KEY-3): passwords and tokens stay in the keychain.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};
use crate::leftovers::{self, LeftoverEntry};

/// Most saved servers.
pub const MAX_PROFILES: usize = 64;
/// Longest text field (key, address, name, username) in bytes.
pub const MAX_PROFILE_FIELD_BYTES: usize = 300;
/// Most accounts remembered per saved server.
pub const MAX_PROFILE_ACCOUNTS: usize = 16;

/// One saved server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileEntry {
    /// The server key (`ServerKey`), unique in the file.
    pub key: String,
    /// The address as the user typed it.
    pub address: String,
    /// The name shown in the list.
    #[serde(default)]
    pub name: String,
    /// The last username signed in with.
    #[serde(default)]
    pub username: String,
    /// Unix seconds of the last sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_connected: Option<i64>,
    /// User ids that signed in to this server, so removing it can clear
    /// their keychain entries.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<i64>,
    /// Accounts a log out left something of, as a file from before
    /// [`ProfileFile::leftovers`] says it. Read, never written.
    #[serde(default, skip_serializing)]
    pub unremoved: Vec<i64>,
    /// The account whose sign-in the keychain keeps for this server, if any:
    /// its session, and its password (Remember password) unless
    /// `session_only`. Neither is ever here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remembered: Option<i64>,
    /// Only the session of `remembered` is kept (Auto connect without
    /// Remember password). Absent in files of before, which kept both.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub session_only: bool,
    /// Sign in with what is kept at launch (Auto connect).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_login: bool,
    /// Content from other sites on this server (UI-21): `"auto"`, `"ask"`,
    /// or absent when the user has not chosen. A value that is not a short
    /// string reads as absent.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "short_text"
    )]
    pub external_content: Option<String>,
    /// The name the server gives itself, as last heard.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub own_name: String,
    /// The hash of the server's icon, as last heard.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "short_text"
    )]
    pub icon: Option<String>,
    /// The protocol epoch the server last said it speaks: an update that
    /// speaks another waits for it (D-362).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_known_epoch: Option<u32>,
    /// Unix seconds when that was heard first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch_since: Option<i64>,
}

/// A string of at most [`MAX_PROFILE_FIELD_BYTES`]; anything else is `None`.
fn short_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if s.len() <= MAX_PROFILE_FIELD_BYTES => Some(s),
        _ => None,
    })
}

/// The saved servers, in list order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileFile {
    /// The servers, first shown first.
    #[serde(default)]
    pub servers: Vec<ProfileEntry>,
    /// What is still to be removed from this PC, the oldest first. Its
    /// servers may have left the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leftovers: Vec<LeftoverEntry>,
}

impl Document for ProfileFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["servers", "leftovers"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl ProfileFile {
    /// Whether both lists are within the entry and length caps, the servers
    /// with unique, non-empty keys.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        if self.servers.len() > MAX_PROFILES || !leftovers::within_bounds(&self.leftovers) {
            return false;
        }
        let mut keys = std::collections::BTreeSet::new();
        self.servers.iter().all(|e| {
            !e.key.is_empty()
                && e.accounts.len() <= MAX_PROFILE_ACCOUNTS
                && e.unremoved.len() <= MAX_PROFILE_ACCOUNTS
                && [&e.key, &e.address, &e.name, &e.username, &e.own_name]
                    .iter()
                    .all(|f| f.len() <= MAX_PROFILE_FIELD_BYTES)
                && keys.insert(e.key.as_str())
        })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file is an empty list.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded or a key repeats.
    pub fn load(path: &Path) -> Result<DocFile<Self>, PersistError> {
        let doc = DocFile::<Self>::load(path)?;
        if doc.value.within_bounds() {
            Ok(doc)
        } else {
            Err(PersistError::Corrupt {
                file: file_name(path),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> ProfileEntry {
        ProfileEntry {
            key: key.into(),
            address: format!("{key}:8443"),
            name: "Home".into(),
            username: "alice".into(),
            last_connected: Some(1_700_000_000),
            accounts: vec![7],
            unremoved: Vec::new(),
            remembered: Some(7),
            session_only: true,
            auto_login: true,
            external_content: Some("ask".into()),
            own_name: "Friends".into(),
            icon: Some("0123456789abcdef".into()),
            last_known_epoch: Some(2),
            epoch_since: Some(1_700_000_000),
        }
    }

    #[test]
    fn round_trips_keeps_unknown_keys_and_stays_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("profiles.json");
        std::fs::write(&file, r#"{"version":1,"servers":[],"later":true}"#).unwrap();
        let mut doc = ProfileFile::load(&file).unwrap();
        doc.value.servers.push(entry("chat.example.org"));
        let left = LeftoverEntry {
            key: "gone.example.org".into(),
            user: 8,
            login: true,
            ..LeftoverEntry::default()
        };
        doc.value.leftovers.push(left.clone());
        doc.save().unwrap();
        let mut again = ProfileFile::load(&file).unwrap();
        assert_eq!(again.value.servers, vec![entry("chat.example.org")]);
        assert_eq!(again.value.leftovers, vec![left]);
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(raw.contains("\"later\""), "unknown keys are kept");
        assert!(owncord_platform::is_owner_only(&file).unwrap());
        again.value.leftovers.clear();
        again.save().unwrap();
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("leftovers"), "nothing is left");
    }

    /// The marks of an older version are read and not written again.
    #[test]
    fn the_marks_of_an_older_file_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("profiles.json");
        let body = r#"{"version":1,"servers":[{"key":"a","address":"a","unremoved":[7]}]}"#;
        std::fs::write(&file, body).unwrap();
        let doc = ProfileFile::load(&file).unwrap();
        assert_eq!(doc.value.servers[0].unremoved, [7]);
        assert!(doc.value.leftovers.is_empty());
        doc.save().unwrap();
        let again = ProfileFile::load(&file).unwrap();
        assert!(again.value.servers[0].unremoved.is_empty());
    }

    #[test]
    fn an_odd_external_content_value_reads_as_absent() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("profiles.json");
        let long = "a".repeat(MAX_PROFILE_FIELD_BYTES + 1);
        let body = format!(
            r#"{{"version":1,"servers":[{{"key":"a","address":"a","external_content":5}},{{"key":"b","address":"b","external_content":"{long}"}},{{"key":"c","address":"c","external_content":null}},{{"key":"d","address":"d","external_content":"ask"}}]}}"#
        );
        std::fs::write(&file, body).unwrap();
        let doc = ProfileFile::load(&file).unwrap();
        let read: Vec<_> = doc
            .value
            .servers
            .iter()
            .map(|e| e.external_content.as_deref())
            .collect();
        assert_eq!(read, [None, None, None, Some("ask")]);
    }

    #[test]
    fn a_repeated_key_or_an_oversized_field_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("profiles.json");
        let twice = ProfileFile {
            servers: vec![entry("a"), entry("a")],
            ..ProfileFile::default()
        };
        assert!(!twice.within_bounds());
        let left = |key: &str, n| ProfileFile {
            leftovers: vec![
                LeftoverEntry {
                    key: key.into(),
                    ..LeftoverEntry::default()
                };
                n
            ],
            ..ProfileFile::default()
        };
        assert!(left("a", leftovers::MAX_LEFTOVERS).within_bounds());
        assert!(!left("a", leftovers::MAX_LEFTOVERS + 1).within_bounds());
        assert!(!left("", 1).within_bounds());
        let long = "n".repeat(MAX_PROFILE_FIELD_BYTES + 1);
        let body =
            format!(r#"{{"version":1,"servers":[{{"key":"a","address":"a","name":"{long}"}}]}}"#);
        std::fs::write(&file, body).unwrap();
        assert!(matches!(
            ProfileFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }
}
