//! The user's own themes, `<config>/themes.json` (UI-126). Their background
//! pictures are files of their own, `<data>/themes/<file>.jpg`.
//!
//! Persistence only: `owncord-client` decides what a colour or a trial
//! means.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most themes kept.
pub const MAX_THEMES: usize = 20;
/// Longest name, in characters.
pub const MAX_THEME_NAME_CHARS: usize = 40;
/// Most colours in one theme; there are fewer names than this.
pub const MAX_THEME_COLORS: usize = 128;
/// Longest colour name and value in bytes.
const MAX_COLOR_FIELD_BYTES: usize = 64;

/// The background picture of a theme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePicture {
    /// Its file in `<data>/themes/`, without the extension: a random id.
    pub file: String,
    /// How much the chat's own colour covers it, percent.
    pub dim: u8,
    /// Its blur, px.
    pub blur: u8,
}

/// One theme.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTheme {
    /// A random id.
    pub id: String,
    /// The name the user gave it.
    pub name: String,
    /// The built-in theme that gives the colours this one leaves out.
    pub base: String,
    /// Colour name (`bg-primary`) to `#rrggbb` or `#rrggbbaa`.
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
    /// Set when it has a background picture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<ThemePicture>,
}

/// A theme that was switched on and not kept yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeTrial {
    /// The theme to go back to; `None` for the built-in one.
    #[serde(default)]
    pub previous: Option<String>,
}

/// The themes, and which one is on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemesFile {
    /// The themes, oldest first.
    #[serde(default)]
    pub themes: Vec<SavedTheme>,
    /// The id of the one in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    /// There until the user keeps the theme in use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<ThemeTrial>,
}

impl Document for ThemesFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &["themes", "active", "trial"];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

/// Whether `id` may name a theme or a picture's file: lowercase letters,
/// digits and dashes.
#[must_use]
pub fn valid_theme_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
}

impl ThemesFile {
    /// Whether every list and field is within the caps and every id is
    /// usable and there once.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        let ids: BTreeSet<&str> = self.themes.iter().map(|t| t.id.as_str()).collect();
        ids.len() == self.themes.len()
            && self.themes.len() <= MAX_THEMES
            && self.themes.iter().all(|t| {
                valid_theme_id(&t.id)
                    && t.picture.as_ref().is_none_or(|p| valid_theme_id(&p.file))
                    && t.name.chars().count() <= MAX_THEME_NAME_CHARS
                    && t.base.len() <= MAX_COLOR_FIELD_BYTES
                    && t.colors.len() <= MAX_THEME_COLORS
                    && t.colors.iter().all(|(k, v)| {
                        k.len() <= MAX_COLOR_FIELD_BYTES && v.len() <= MAX_COLOR_FIELD_BYTES
                    })
            })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt.
    ///
    /// # Errors
    ///
    /// As [`DocFile::load`], plus [`PersistError::Corrupt`] when a cap is
    /// exceeded.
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

    fn theme(id: &str) -> SavedTheme {
        SavedTheme {
            id: id.into(),
            name: "Evening plum".into(),
            base: "midnight".into(),
            colors: [("accent".into(), "#e58fd0".into())].into(),
            picture: Some(ThemePicture {
                file: id.into(),
                dim: 60,
                blur: 6,
            }),
        }
    }

    #[test]
    fn round_trips_and_refuses_an_id_that_is_no_file_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("themes.json");
        let mut doc = ThemesFile::load(&file).unwrap();
        assert_eq!(doc.value, ThemesFile::default());
        doc.value.themes = vec![theme("a-1")];
        doc.value.active = Some("a-1".into());
        doc.value.trial = Some(ThemeTrial { previous: None });
        doc.save().unwrap();
        let mut back = ThemesFile::load(&file).unwrap();
        assert_eq!(back.value, doc.value);
        for bad in ["../a", "", "A", "a.b"] {
            back.value.themes = vec![theme(bad)];
            back.save().unwrap();
            let read = ThemesFile::load(&file);
            assert!(matches!(read, Err(PersistError::Corrupt { .. })), "{bad}");
        }
        back.value.themes = vec![theme("a"), theme("a")];
        assert!(!back.value.within_bounds(), "one id twice");
    }
}
