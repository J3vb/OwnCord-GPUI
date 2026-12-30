//! The keys the user picks for an action (D-630). [`crate::keybinds`] says
//! how one is stored.

use super::*;

const NAMED: &[&str] = &["shortcut", "hotkey", "keybind"];

pub(super) fn keys() -> [SettingDef; 8] {
    use SettingGroup::{App, Voice};
    let key = |key, group, default: i64, keywords| {
        let kind = SettingKind::Int {
            min: 0,
            max: crate::keybinds::MAX_CODE,
        };
        def(key, group, kind, SettingValue::Int(default), keywords)
    };
    let held = |letter: u8, mods: i64| crate::keybinds::NAMED + mods + i64::from(letter);
    let ctrl = crate::keybinds::CTRL;
    let shift = crate::keybinds::SHIFT;
    [
        key(
            DISCONNECT_KEY,
            Voice,
            0,
            &["shortcut", "hotkey", "hang up", "leave"],
        ),
        key(
            STREAMER_KEY,
            Voice,
            0,
            &["shortcut", "hotkey", "stream", "hide"],
        ),
        key(SEARCH_KEY, App, held(b'F', ctrl), NAMED),
        key(UPLOAD_KEY, App, held(b'U', ctrl + shift), NAMED),
        key(EMOJI_KEY, App, held(b'E', ctrl), NAMED),
        key(GIF_KEY, App, held(b'G', ctrl), NAMED),
        key(CAMERA_KEY, App, held(b'V', ctrl + shift), NAMED),
        key(SCREEN_SHARE_KEY, App, 0, NAMED),
    ]
}
