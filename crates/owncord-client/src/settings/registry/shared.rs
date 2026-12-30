//! What others may see of what this computer does.

use super::*;

/// The switches of the game and the song, on at first.
pub(super) fn shared() -> [SettingDef; 2] {
    let switch = |key, words| {
        def(
            key,
            SettingGroup::App,
            SettingKind::Bool,
            SettingValue::Bool(true),
            words,
        )
    };
    [
        switch(SHARE_GAME, &["game", "playing", "activity", "status"]),
        switch(
            SHARE_MUSIC,
            &["song", "listening", "spotify", "player", "activity"],
        ),
    ]
}
