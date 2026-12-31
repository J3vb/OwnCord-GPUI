//! What one account wrote and did not send,
//! `<data>/accounts/<server-key-hash>/<userId>/outbox.sealed` (section 11).
//!
//! Persistence only: this is the document inside the sealed file.
//! `owncord-client` seals and opens it (the key lives in the keychain) and
//! decides what goes in. A file that cannot be read is moved aside, never
//! deleted: it may hold text the user wrote.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::atomic::{MAX_DOCUMENT_BYTES, read_capped};
use crate::document::{Access, DocFile, Document, Migration};
use crate::error::PersistError;

/// The file name in the account directory.
pub const UNSENT_FILE: &str = "outbox.sealed";

/// The name an unreadable file gets (the previous one is replaced).
pub const UNSENT_SET_ASIDE: &str = "outbox.sealed.set-aside";

/// A message that was sent and never acknowledged.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentSend {
    /// Its `client_message_id`.
    pub id: String,
    /// The channel, DM or thread.
    pub channel: i64,
    /// The text.
    pub content: String,
    /// The message it replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<i64>,
    /// Whether the reply pings its author.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply_ping: bool,
}

impl std::fmt::Debug for UnsentSend {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsentSend")
            .field("id", &self.id)
            .field("channel", &self.channel)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// A mention picked in a draft: the text shown and the token sent.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentMention {
    /// The text in the draft.
    pub text: String,
    /// The id token sent in its place.
    pub token: String,
}

/// The message a draft replies to.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentReply {
    /// The message.
    pub message: i64,
    /// Its author's name, for the bar above the message box.
    pub name: String,
    /// Whether the reply pings its author.
    #[serde(default)]
    pub ping: bool,
}

/// The GIF picked for a draft.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentGif {
    /// The address that is sent.
    pub url: String,
    /// The small form's address.
    pub preview: String,
    /// Its title.
    #[serde(default)]
    pub title: String,
}

/// Text left in a message box.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentDraft {
    /// The channel, DM or thread.
    pub channel: i64,
    /// The text.
    pub text: String,
    /// The mentions picked in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<UnsentMention>,
    /// The message it replies to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<UnsentReply>,
    /// The GIF that goes with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gif: Option<UnsentGif>,
}

impl std::fmt::Debug for UnsentDraft {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnsentDraft")
            .field("channel", &self.channel)
            .field("text_len", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// The document inside the sealed file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsentFile {
    /// Messages not acknowledged, oldest first.
    #[serde(default)]
    pub sends: Vec<UnsentSend>,
    /// Text left in message boxes, the one changed last at the end.
    #[serde(default)]
    pub drafts: Vec<UnsentDraft>,
}

impl Document for UnsentFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["sends", "drafts"];

    fn migrations() -> &'static [Migration] {
        &[]
    }

    /// The size limit of the file is the only cap.
    fn within_bounds(&self) -> bool {
        true
    }
}

impl UnsentFile {
    /// The file in `dir`.
    #[must_use]
    pub fn path_in(dir: &Path) -> PathBuf {
        dir.join(UNSENT_FILE)
    }

    /// Whether there is nothing to keep.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sends.is_empty() && self.drafts.is_empty()
    }

    /// The sealed bytes in `dir`; `None` when there is no file. Blocking.
    ///
    /// # Errors
    ///
    /// Any [`PersistError`] of the read.
    pub fn read_sealed(dir: &Path) -> Result<Option<Vec<u8>>, PersistError> {
        read_capped(&Self::path_in(dir), MAX_DOCUMENT_BYTES)
    }

    /// Moves an unreadable file out of the way of the next save. Blocking.
    pub fn set_aside(dir: &Path) {
        let _ = std::fs::rename(Self::path_in(dir), dir.join(UNSENT_SET_ASIDE));
    }

    /// Removes the file: nothing is unsent any more. Blocking.
    ///
    /// # Errors
    ///
    /// [`PersistError::Io`]; a missing file is success.
    pub fn remove(dir: &Path) -> Result<(), PersistError> {
        let path = Self::path_in(dir);
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(crate::error::io_err(&path)(e))
            }
            _ => Ok(()),
        }
    }

    /// The document in the opened bytes `plain`.
    ///
    /// # Errors
    ///
    /// [`PersistError::Corrupt`], or [`PersistError::NewerVersion`] when a
    /// newer client wrote it.
    pub fn decode(plain: &[u8]) -> Result<Self, PersistError> {
        let doc = DocFile::<Self>::decode(Path::new(UNSENT_FILE), plain)?;
        match doc.access() {
            Access::ReadWrite => Ok(doc.value),
            _ => Err(PersistError::NewerVersion {
                file: UNSENT_FILE.to_owned(),
                found: Self::VERSION.saturating_add(1),
                supported: Self::VERSION,
            }),
        }
    }

    /// The bytes to seal: the fields and the current `version`.
    ///
    /// # Errors
    ///
    /// [`PersistError::Corrupt`] if the value does not serialize.
    pub fn encode(&self) -> Result<Vec<u8>, PersistError> {
        let corrupt = || PersistError::Corrupt {
            file: UNSENT_FILE.to_owned(),
        };
        let Value::Object(mut fields) = serde_json::to_value(self).map_err(|_| corrupt())? else {
            return Err(corrupt());
        };
        fields.insert("version".to_owned(), Value::from(Self::VERSION));
        serde_json::to_vec(&Value::Object(fields)).map_err(|_| corrupt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_never_prints_the_text() {
        let file = UnsentFile {
            sends: vec![UnsentSend {
                id: "1800000000000:6f1c2b9e-3d4a-4b5c-8d6e-7f8091a2b3c4".into(),
                channel: 5,
                content: "private words".into(),
                reply_to: Some(9),
                reply_ping: true,
            }],
            drafts: vec![UnsentDraft {
                channel: 6,
                text: "private too".into(),
                mentions: vec![UnsentMention {
                    text: "@a".into(),
                    token: "<@1>".into(),
                }],
                reply: Some(UnsentReply {
                    message: 9,
                    name: "ann".into(),
                    ping: false,
                }),
                gif: Some(UnsentGif {
                    url: "https://klipy.com/private.gif".into(),
                    ..UnsentGif::default()
                }),
            }],
        };
        assert_eq!(UnsentFile::decode(&file.encode().unwrap()).unwrap(), file);
        assert!(!format!("{file:?}").contains("private"));
        assert!(UnsentFile::default().is_empty() && !file.is_empty());
    }

    #[test]
    fn junk_and_newer_documents_are_refused() {
        for bad in [&b"nope"[..], br#"{"version":2,"sends":[]}"#] {
            assert!(UnsentFile::decode(bad).is_err());
        }
    }

    #[test]
    fn set_aside_keeps_the_bytes_and_remove_takes_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(UnsentFile::read_sealed(dir.path()).unwrap(), None);
        UnsentFile::remove(dir.path()).unwrap();
        std::fs::write(UnsentFile::path_in(dir.path()), b"x").unwrap();
        UnsentFile::set_aside(dir.path());
        assert_eq!(UnsentFile::read_sealed(dir.path()).unwrap(), None);
        assert_eq!(
            std::fs::read(dir.path().join(UNSENT_SET_ASIDE)).unwrap(),
            b"x"
        );
    }
}
