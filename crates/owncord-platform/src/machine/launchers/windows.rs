//! Reading Steam's folder and the game keys from the registry.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/game_activity/win.rs`.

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
