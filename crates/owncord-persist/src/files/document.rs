//! Versioned JSON documents (section 11.2).
//!
//! Every document is a JSON object with a top-level `version`. Older
//! documents are upgraded by ordered, pure migrations; a newer document is
//! opened read-only and saving it is refused; top-level keys this build does
//! not know are kept on save. A corrupt document is an error and is never
//! replaced silently (TLS-12).

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::atomic::{MAX_DOCUMENT_BYTES, StagedWrite, read_capped};
use crate::error::{PersistError, file_name};

/// The key that holds the document version.
const VERSION_KEY: &str = "version";

/// A migration failed; the document is treated as corrupt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("migration failed")]
pub struct MigrationError;

/// Upgrades a document object from one version to the next. Pure: it sees
/// only the object and must not touch the `version` key.
pub type Migration = fn(&mut Map<String, Value>) -> Result<(), MigrationError>;

/// A versioned document type.
///
/// On save, the keys listed in [`Document::KEYS`] are owned by the type:
/// their old values are dropped first, so a field that now serializes to
/// nothing (`skip_serializing_if`) is removed rather than kept. Every other
/// top-level key is preserved.
pub trait Document: Serialize + DeserializeOwned + Default {
    /// Current version, at least 1.
    const VERSION: u32;

    /// Every top-level key the type reads or writes (serde names).
    const KEYS: &'static [&'static str];

    /// `migrations()[i]` upgrades version `i + 1` to `i + 2`; the slice has
    /// `VERSION - 1` entries.
    fn migrations() -> &'static [Migration];

    /// Whether every list and field is within the type's caps.
    /// [`DocFile::load`] takes a file over them as corrupt; who changes a
    /// document asks it before saving.
    #[must_use]
    fn within_bounds(&self) -> bool;
}

/// Whether a loaded document may be saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Normal.
    ReadWrite,
    /// Written by a newer client: readable, never saved.
    ReadOnly {
        /// Version found on disk.
        found: u32,
    },
}

/// A document loaded from (or destined for) one file.
#[derive(Debug)]
pub struct DocFile<T> {
    path: PathBuf,
    raw: Map<String, Value>,
    access: Access,
    /// The document value; edit it, then [`DocFile::encode`] or
    /// [`DocFile::save`].
    pub value: T,
}

impl<T: Document> DocFile<T> {
    /// Loads `path`; a missing file gives the default document.
    ///
    /// # Errors
    ///
    /// [`PersistError::Corrupt`] for invalid JSON, a missing or bad
    /// `version`, a failed migration, a shape error or a document over its
    /// caps ([`Document::within_bounds`]);
    /// [`PersistError::NewerVersion`] for a newer document this build cannot
    /// read; [`PersistError::TooLarge`] and [`PersistError::Io`].
    pub fn load(path: &Path) -> Result<Self, PersistError> {
        let Some(bytes) = read_capped(path, MAX_DOCUMENT_BYTES)? else {
            return Ok(Self {
                path: path.to_path_buf(),
                raw: Map::new(),
                access: Access::ReadWrite,
                value: T::default(),
            });
        };
        let doc = Self::decode(path, &bytes)?;
        if doc.value.within_bounds() {
            Ok(doc)
        } else {
            Err(PersistError::Corrupt {
                file: file_name(path),
            })
        }
    }

    /// Decodes `bytes` as the content of `path`.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`].
    pub fn decode(path: &Path, bytes: &[u8]) -> Result<Self, PersistError> {
        let corrupt = || PersistError::Corrupt {
            file: file_name(path),
        };
        let mut raw: Map<String, Value> = serde_json::from_slice(bytes).map_err(|_| corrupt())?;
        let version = raw
            .get(VERSION_KEY)
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v >= 1)
            .ok_or_else(corrupt)?;
        let access = if version > T::VERSION {
            Access::ReadOnly { found: version }
        } else {
            let migrations = T::migrations();
            let mut at = version;
            while at < T::VERSION {
                let index = usize::try_from(at.saturating_sub(1)).map_err(|_| corrupt())?;
                let step = migrations.get(index).ok_or_else(corrupt)?;
                step(&mut raw).map_err(|_| corrupt())?;
                at = at.saturating_add(1);
            }
            Access::ReadWrite
        };
        let value: T = match serde_json::from_value(Value::Object(raw.clone())) {
            Ok(v) => v,
            Err(_) => {
                return Err(match access {
                    Access::ReadOnly { found } => PersistError::NewerVersion {
                        file: file_name(path),
                        found,
                        supported: T::VERSION,
                    },
                    Access::ReadWrite => corrupt(),
                });
            }
        };
        Ok(Self {
            path: path.to_path_buf(),
            raw,
            access,
            value,
        })
    }

    /// Whether the document may be saved.
    #[must_use]
    pub fn access(&self) -> Access {
        self.access
    }

    /// The file this document belongs to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The bytes to write: the value's fields over the loaded object (so
    /// unknown keys stay) with `version` set to the current version.
    ///
    /// # Errors
    ///
    /// [`PersistError::NewerVersion`] for a read-only document;
    /// [`PersistError::Corrupt`] if the value does not serialize to an
    /// object.
    pub fn encode(&self) -> Result<Vec<u8>, PersistError> {
        if let Access::ReadOnly { found } = self.access {
            return Err(PersistError::NewerVersion {
                file: file_name(&self.path),
                found,
                supported: T::VERSION,
            });
        }
        let corrupt = || PersistError::Corrupt {
            file: file_name(&self.path),
        };
        let Value::Object(fields) = serde_json::to_value(&self.value).map_err(|_| corrupt())?
        else {
            return Err(corrupt());
        };
        let mut out = self.raw.clone();
        for key in T::KEYS {
            out.remove(*key);
        }
        out.extend(fields);
        out.insert(VERSION_KEY.to_owned(), Value::from(T::VERSION));
        serde_json::to_vec_pretty(&Value::Object(out)).map_err(|_| corrupt())
    }

    /// Encodes and writes the document atomically (blocking; the writer task
    /// calls this on the blocking pool).
    ///
    /// # Errors
    ///
    /// As [`DocFile::encode`] and [`crate::write_atomic`].
    pub fn save(&self) -> Result<(), PersistError> {
        let bytes = self.encode()?;
        StagedWrite::stage(&self.path, &bytes)?.commit()
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    /// Version 3: `name` was `title` in version 1; `count` arrived in 2.
    #[derive(Debug, Default, Serialize, Deserialize, PartialEq)]
    struct Settings {
        name: String,
        count: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme: Option<String>,
    }

    fn v1_to_v2(map: &mut Map<String, Value>) -> Result<(), MigrationError> {
        let title = map.remove("title").ok_or(MigrationError)?;
        map.insert("name".into(), title);
        Ok(())
    }

    fn v2_to_v3(map: &mut Map<String, Value>) -> Result<(), MigrationError> {
        map.entry("count").or_insert(Value::from(0));
        Ok(())
    }

    impl Document for Settings {
        const VERSION: u32 = 3;
        const KEYS: &'static [&'static str] = &["name", "count", "theme"];
        fn migrations() -> &'static [Migration] {
            &[v1_to_v2, v2_to_v3]
        }
        fn within_bounds(&self) -> bool {
            self.count <= 100
        }
    }

    fn path() -> &'static Path {
        Path::new("settings.json")
    }

    #[test]
    fn old_document_is_migrated_in_order() {
        let doc = DocFile::<Settings>::decode(path(), br#"{"version":1,"title":"a"}"#).unwrap();
        assert_eq!(
            doc.value,
            Settings {
                name: "a".into(),
                count: 0,
                theme: None,
            }
        );
        assert_eq!(doc.access(), Access::ReadWrite);
        let out: Value = serde_json::from_slice(&doc.encode().unwrap()).unwrap();
        assert_eq!(out["version"], 3);
    }

    #[test]
    fn unknown_keys_survive_a_save() {
        let mut doc = DocFile::<Settings>::decode(
            path(),
            br#"{"version":3,"name":"a","count":1,"future":[1]}"#,
        )
        .unwrap();
        doc.value.count = 2;
        let out: Value = serde_json::from_slice(&doc.encode().unwrap()).unwrap();
        assert_eq!(out["future"], serde_json::json!([1]));
        assert_eq!(out["count"], 2);
    }

    #[test]
    fn a_cleared_optional_field_stays_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(
            &file,
            br#"{"version":3,"name":"a","count":1,"theme":"dark","x":1}"#,
        )
        .unwrap();
        let mut doc = DocFile::<Settings>::load(&file).unwrap();
        assert_eq!(doc.value.theme.as_deref(), Some("dark"));
        doc.value.theme = None;
        doc.save().unwrap();
        let again = DocFile::<Settings>::load(&file).unwrap();
        assert_eq!(again.value.theme, None);
        let raw: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(raw.get("theme").is_none());
        assert_eq!(raw["x"], 1);
    }

    #[test]
    fn keys_cover_every_serialized_field() {
        let full = Settings {
            theme: Some("t".into()),
            ..Settings::default()
        };
        let Value::Object(map) = serde_json::to_value(full).unwrap() else {
            panic!("not an object");
        };
        for key in map.keys() {
            assert!(Settings::KEYS.contains(&key.as_str()), "{key}");
        }
    }

    #[test]
    fn newer_version_opens_read_only_and_refuses_save() {
        let doc =
            DocFile::<Settings>::decode(path(), br#"{"version":9,"name":"a","count":1}"#).unwrap();
        assert_eq!(doc.access(), Access::ReadOnly { found: 9 });
        assert_eq!(doc.value.name, "a");
        assert!(matches!(
            doc.encode(),
            Err(PersistError::NewerVersion {
                found: 9,
                supported: 3,
                ..
            })
        ));
    }

    #[test]
    fn newer_version_with_unreadable_shape_is_newer_not_corrupt() {
        let err = DocFile::<Settings>::decode(path(), br#"{"version":9,"name":7}"#).unwrap_err();
        assert!(matches!(err, PersistError::NewerVersion { .. }));
    }

    #[test]
    fn corrupt_inputs_are_errors_not_defaults() {
        for bad in [
            &b"not json"[..],
            br#"[1,2]"#,
            br#"{"name":"a","count":1}"#,
            br#"{"version":0,"name":"a","count":1}"#,
            br#"{"version":"3","name":"a","count":1}"#,
            br#"{"version":3,"name":5,"count":1}"#,
            br#"{"version":1}"#,
        ] {
            let err = DocFile::<Settings>::decode(path(), bad).unwrap_err();
            assert!(matches!(err, PersistError::Corrupt { .. }), "{bad:?}");
        }
    }

    #[test]
    fn corrupt_file_on_disk_is_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        std::fs::write(&file, b"{truncated").unwrap();
        assert!(matches!(
            DocFile::<Settings>::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
        assert_eq!(std::fs::read(&file).unwrap(), b"{truncated");
    }

    #[test]
    fn a_file_over_its_caps_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        for (count, loads) in [(100, true), (101, false)] {
            let text = format!(r#"{{"version":3,"name":"a","count":{count}}}"#);
            std::fs::write(&file, text).unwrap();
            match DocFile::<Settings>::load(&file) {
                Ok(_) => assert!(loads, "{count}"),
                Err(PersistError::Corrupt { .. }) => assert!(!loads, "{count}"),
                Err(e) => panic!("{e}"),
            }
        }
    }

    #[test]
    fn missing_file_is_default_and_saves() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let mut doc = DocFile::<Settings>::load(&file).unwrap();
        assert_eq!(doc.value, Settings::default());
        doc.value.name = "x".into();
        doc.save().unwrap();
        let again = DocFile::<Settings>::load(&file).unwrap();
        assert_eq!(again.value.name, "x");
        assert!(owncord_platform::is_owner_only(&file).unwrap());
    }
}
