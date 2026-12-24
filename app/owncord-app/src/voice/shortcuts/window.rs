//! The key presses of our own windows.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use gpui::{App, KeyDownEvent, Modifiers};
use owncord_client::platform::global_keys::{Held, KeyCode};

use super::{Toggle, VoiceKeys, show_held, toggle};

/// A key press in our window, before the focused control gets it. Returns
/// whether it was one of these shortcuts; a held key counts once.
pub fn key_down(event: &KeyDownEvent, cx: &mut App) -> bool {
    let m = event.keystroke.modifiers;
    if !m.control || m.alt || m.platform || m.function {
        return false;
    }
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return false;
    };
    let name = event.keystroke.key.as_str();
    let (what, leave) = if m.shift {
        let Some(key) = KeyCode::from_key_name(name) else {
            return false;
        };
        let picked = keys.picked();
        let twice = keys.seen_twice(key);
        let key = Some(key);
        if key == picked.mute {
            (Toggle::Mute, twice)
        } else if key == picked.deafen {
            (Toggle::Deafen, twice)
        } else if key == picked.disconnect {
            (Toggle::Disconnect, false)
        } else if key == picked.streamer {
            (Toggle::Streamer, false)
        } else {
            return false;
        }
    } else {
        match name {
            "m" => (Toggle::Mute, false),
            "d" => (Toggle::Deafen, false),
            _ => return false,
        }
    };
    let keys = cx.global_mut::<VoiceKeys>();
    let held = keys.down.as_deref() == Some(name) || event.is_held;
    keys.down = Some(name.to_owned());
    keys.here = Held {
        push_to_talk: false,
        mute: what == Toggle::Mute,
        deafen: what == Toggle::Deafen,
    };
    show_held(cx);
    if !leave && !held {
        toggle(what, cx);
    }
    true
}

/// A key went up in our window, or `None`: whatever was down may have gone
/// up unseen (the window lost the focus).
pub fn key_up(key: Option<&str>, cx: &mut App) {
    if cx
        .try_global::<VoiceKeys>()
        .is_some_and(|k| k.down.is_some() && key.is_none_or(|key| k.down.as_deref() == Some(key)))
    {
        let keys = cx.global_mut::<VoiceKeys>();
        keys.down = None;
        keys.here = Held::default();
        show_held(cx);
    }
}

/// The modifiers changed: every shortcut needs Ctrl, so without it none is
/// down.
pub fn modifiers_changed(now: Modifiers, cx: &mut App) {
    if !now.control {
        key_up(None, cx);
    }
}
