//! How the user left the window, `<config>/layout.json` (section 11.1): where
//! it stood, whether the member list was hidden, and per server the folded
//! groups of the sidebar and the member list and the open DM tabs. And what
//! the user last picked in the emoji picker, and the widths of the member
//! list and the thread panel.
//!
//! Persistence only; the view models decide what a value does. A group is
//! kept under the id its list gives it, which no rename changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::document::{DocFile, Document, Migration};
use crate::error::{PersistError, file_name};

/// Most servers with a saved layout.
pub const MAX_LAYOUT_SERVERS: usize = 256;
/// Most folded groups kept per server.
pub const MAX_LAYOUT_GROUPS: usize = 2_000;
/// Most open DM tabs kept per server.
pub const MAX_LAYOUT_TABS: usize = 100;
/// Most recent stickers kept per server.
pub const MAX_LAYOUT_STICKERS: usize = 8;
/// The widest or highest window, in logical pixels.
pub const MAX_WINDOW_SIDE: u32 = 32_767;
/// The farthest a window's corner may be from the first screen's.
pub const MAX_WINDOW_OFFSET: i32 = 1_000_000;
/// Longest name of a server folder, in characters.
pub const MAX_FOLDER_NAME_CHARS: usize = 32;
/// Most recent emoji kept.
pub const MAX_LAYOUT_EMOJI: usize = 20;
/// Longest server key, group id or emoji in bytes.
pub const MAX_LAYOUT_FIELD_BYTES: usize = 1_024;

/// Longest welcome message kept, in bytes: 500 characters.
pub const MAX_LAYOUT_WELCOME_BYTES: usize = 2_000;

/// The layout of one server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLayout {
    /// The folded groups, by group id.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub folded: BTreeSet<String>,
    /// The DMs with an open tab, newest first, by channel id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dm_tabs: Vec<i64>,
    /// The account (user id) the tabs are of; `None` without tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_user: Option<i64>,
    /// The DM popup's width and height in logical pixels, once the user
    /// chose them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dm_popup: Option<(u32, u32)>,
    /// The stickers sent last, newest first, by sticker id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stickers: Vec<i64>,
    /// The account (user id) that sent them; `None` without any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sticker_user: Option<i64>,
    /// The welcome message the user closed; another one shows again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcome_closed: Option<String>,
}

/// A place in the row of server tabs: one server, or a folder of them.
/// Servers are named by key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabPlace {
    /// A server on its own.
    Server(String),
    /// Several servers under one tab.
    Folder(TabFolder),
}

/// A folder in the row of server tabs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabFolder {
    /// Tells it apart from the other folders.
    pub id: u32,
    /// Its name; empty until the user gives one.
    #[serde(default)]
    pub name: String,
    /// Its colour, by place in the palette.
    #[serde(default)]
    pub color: u8,
    /// Its servers, in order.
    pub servers: Vec<String>,
}

impl TabPlace {
    /// The servers it holds, in order.
    #[must_use]
    pub fn servers(&self) -> &[String] {
        match self {
            Self::Server(key) => std::slice::from_ref(key),
            Self::Folder(folder) => &folder.servers,
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Server(_) => "",
            Self::Folder(folder) => &folder.name,
        }
    }
}

/// Where the main window stood, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowPlace {
    /// The left edge.
    pub x: i32,
    /// The top edge.
    pub y: i32,
    /// The width; of the window underneath while it is maximized.
    pub width: u32,
    /// The height, likewise.
    pub height: u32,
    /// Whether it fills the screen.
    #[serde(default)]
    pub maximized: bool,
}

impl WindowPlace {
    fn within_bounds(&self) -> bool {
        let side = 1..=MAX_WINDOW_SIDE;
        let offset = -MAX_WINDOW_OFFSET..=MAX_WINDOW_OFFSET;
        side.contains(&self.width)
            && side.contains(&self.height)
            && offset.contains(&self.x)
            && offset.contains(&self.y)
    }
}

/// The window's layout and every server's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayoutFile {
    /// Where the window stood; `None` before it was ever placed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowPlace>,
    /// The user hid the member list.
    #[serde(default)]
    pub members_hidden: bool,
    /// The sidebar leaves out the channels the user muted.
    #[serde(default)]
    pub hide_muted: bool,
    /// The user was told that closing the window leaves the app in the tray.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tray_told: bool,
    /// The emoji picked last, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recent_emoji: Vec<String>,
    /// The emoji skin tone: 0 none, then 1 light to 5 dark.
    #[serde(default)]
    pub skin_tone: u8,
    /// The thread panel's width in logical pixels, once the user chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_width: Option<u32>,
    /// The member list's width in logical pixels, once the user chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_width: Option<u32>,
    /// The server shown last, by key: a launch shows it first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_server: Option<String>,
    /// The order of the server tabs and their folders; a server not named
    /// here stands at the end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabPlace>,
    /// The layouts, by server key.
    #[serde(default)]
    pub servers: BTreeMap<String, ServerLayout>,
}

impl Document for LayoutFile {
    const VERSION: u32 = 1;
    const KEYS: &'static [&'static str] = &[
        "window",
        "members_hidden",
        "hide_muted",
        "tray_told",
        "recent_emoji",
        "skin_tone",
        "thread_width",
        "member_width",
        "shown_server",
        "tabs",
        "servers",
    ];

    fn migrations() -> &'static [Migration] {
        &[]
    }
}

impl LayoutFile {
    /// Whether the file is within its caps.
    #[must_use]
    pub fn within_bounds(&self) -> bool {
        let fits = |s: &String| !s.is_empty() && s.len() <= MAX_LAYOUT_FIELD_BYTES;
        let side = 1..=MAX_WINDOW_SIDE;
        self.window.is_none_or(|w| w.within_bounds())
            && self.recent_emoji.len() <= MAX_LAYOUT_EMOJI
            && self.recent_emoji.iter().all(fits)
            && self.shown_server.as_ref().is_none_or(fits)
            && self.tabs.iter().map(|p| p.servers().len()).sum::<usize>() <= MAX_LAYOUT_SERVERS
            && self.tabs.len() <= MAX_LAYOUT_SERVERS
            && (self.tabs.iter()).all(|p| {
                p.servers().iter().all(fits) && p.name().chars().count() <= MAX_FOLDER_NAME_CHARS
            })
            && self.servers.len() <= MAX_LAYOUT_SERVERS
            && self.servers.iter().all(|(key, s)| {
                fits(key)
                    && s.dm_tabs.len() <= MAX_LAYOUT_TABS
                    && (s.dm_popup).is_none_or(|(w, h)| side.contains(&w) && side.contains(&h))
                    && s.stickers.len() <= MAX_LAYOUT_STICKERS
                    && s.folded.len() <= MAX_LAYOUT_GROUPS
                    && s.folded.iter().all(fits)
                    && (s.welcome_closed.as_ref())
                        .is_none_or(|t| t.len() <= MAX_LAYOUT_WELCOME_BYTES)
            })
    }

    /// Loads the file, treating an out-of-bounds file as corrupt; a missing
    /// file holds no layout.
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

    #[test]
    fn round_trips_and_an_oversized_file_is_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let mut doc = LayoutFile::load(&file).unwrap();
        assert!(doc.value.servers.is_empty());
        let folded = BTreeSet::from(["cat:7".to_owned(), "voice".to_owned()]);
        doc.value.servers.insert(
            "chat.example".into(),
            ServerLayout {
                folded,
                dm_tabs: vec![40, 41],
                dm_user: Some(7),
                dm_popup: Some((480, 530)),
                stickers: vec![3, 1],
                sticker_user: Some(7),
                welcome_closed: Some("Game night on Friday".into()),
            },
        );
        doc.value.members_hidden = true;
        doc.value.hide_muted = true;
        doc.value.recent_emoji = vec!["\u{1F440}".into(), ":wave:".into()];
        doc.value.skin_tone = 3;
        doc.value.thread_width = Some(512);
        doc.value.member_width = Some(300);
        doc.value.tabs = vec![
            TabPlace::Server("home.example".into()),
            TabPlace::Folder(TabFolder {
                id: 2,
                name: "Hobby".into(),
                color: 3,
                servers: vec!["chat.example".into(), "club.example".into()],
            }),
        ];
        doc.value.window = Some(WindowPlace {
            x: -1200,
            y: 40,
            width: 1100,
            height: 700,
            maximized: true,
        });
        doc.save().unwrap();
        assert_eq!(LayoutFile::load(&file).unwrap().value, doc.value);

        let long = "k".repeat(MAX_LAYOUT_FIELD_BYTES + 1);
        doc.value.servers.insert(long, ServerLayout::default());
        doc.save().unwrap();
        assert!(matches!(
            LayoutFile::load(&file),
            Err(PersistError::Corrupt { .. })
        ));
    }

    /// Edge case: a file from before the window and the tabs were kept.
    #[test]
    fn a_file_with_folds_only_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.json");
        let old = r#"{"version":1,"servers":{"chat.example":{"folded":["cat:7"]}}}"#;
        std::fs::write(&file, old).unwrap();
        let read = LayoutFile::load(&file).unwrap().value;
        assert_eq!((read.window, read.members_hidden), (None, false));
        assert!(!read.hide_muted);
        assert_eq!((read.skin_tone, read.thread_width), (0, None));
        assert_eq!(read.member_width, None);
        assert!(read.recent_emoji.is_empty() && read.tabs.is_empty());
        let home = &read.servers["chat.example"];
        assert!(home.folded.contains("cat:7") && home.dm_tabs.is_empty());
        assert_eq!((&home.welcome_closed, home.dm_popup), (&None, None));
    }
}
