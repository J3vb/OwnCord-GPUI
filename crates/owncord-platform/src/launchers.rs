//! What the game launchers write in the Windows registry: Steam's folder, and
//! the installed games of GOG Galaxy and Battle.net. Empty on other systems.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/game_activity/win.rs`.

/// A registry key and the string values read from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegKey {
    /// Single backslashes and no hive (`Software\GOG.com\Games\1207658930`).
    pub path: String,
    /// Name and text.
    pub values: Vec<(String, String)>,
}

/// Steam's install folder, as Steam wrote it.
#[must_use]
pub fn steam_folder() -> Option<String> {
    #[cfg(windows)]
    {
        registry::steam_folder()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The keys where GOG Galaxy and Battle.net list their games, from both the
/// 32 and the 64 bit registry. Blocking.
#[must_use]
pub fn game_keys() -> Vec<RegKey> {
    #[cfg(windows)]
    {
        registry::game_keys()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[cfg(windows)]
mod registry {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

    use super::RegKey;

    /// `KEY_WOW64_64KEY` and `KEY_WOW64_32KEY`: which registry a key is read
    /// from.
    const VIEWS: [u32; 2] = [0x0200, 0x0100];
    /// The most keys read under one parent.
    const MAX_KEYS: usize = 4096;
    /// The longest value kept, in bytes.
    const MAX_VALUE_BYTES: usize = 8192;

    /// The parents, and the values read from each of their keys.
    const PARENTS: &[(&str, &[&str])] = &[
        (r"Software\GOG.com\Games", &["gameName", "path"]),
        (
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
            &[
                "DisplayName",
                "InstallLocation",
                "Publisher",
                "UninstallString",
            ],
        ),
    ];

    pub(super) fn steam_folder() -> Option<String> {
        CURRENT_USER
            .open(r"Software\Valve\Steam")
            .and_then(|key| key.get_string("SteamPath"))
            .ok()
            .filter(|path| !path.is_empty())
    }

    pub(super) fn game_keys() -> Vec<RegKey> {
        let mut found: Vec<RegKey> = Vec::new();
        for (parent, names) in PARENTS {
            for view in VIEWS {
                for key in keys_of(parent, names, view) {
                    if !found.contains(&key) {
                        found.push(key);
                    }
                }
            }
        }
        found
    }

    fn keys_of(parent: &str, names: &[&str], view: u32) -> Vec<RegKey> {
        let Ok(open) = LOCAL_MACHINE.options().read().access(view).open(parent) else {
            return Vec::new();
        };
        let Ok(keys) = open.keys() else {
            return Vec::new();
        };
        keys.take(MAX_KEYS)
            .filter_map(|name| {
                let key = open.options().read().access(view).open(&name).ok()?;
                let values: Vec<(String, String)> = names
                    .iter()
                    .filter_map(|n| Some(((*n).to_owned(), key.get_string(n).ok()?)))
                    .filter(|(_, text)| text.len() <= MAX_VALUE_BYTES)
                    .collect();
                (!values.is_empty()).then(|| RegKey {
                    path: format!(r"{parent}\{name}"),
                    values,
                })
            })
            .collect()
    }
}
