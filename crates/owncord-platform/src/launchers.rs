//! What the game launchers write in the Windows registry: Steam's folder, and
//! the installed games of GOG Galaxy and Battle.net. Empty on other systems.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/game_activity/win.rs`.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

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
        os::steam_folder()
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
        os::game_keys()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}
