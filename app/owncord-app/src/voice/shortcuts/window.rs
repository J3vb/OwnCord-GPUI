//! The key presses of our own windows.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/pages/main-page/globalVoiceKeys.ts` and
//! `Client/src/features/settings/GlobalKeybinds.ts`.

use gpui::{App, KeyDownEvent, Modifiers};
use owncord_client::keybinds::KeyCombo;
use owncord_client::platform::global_keys::{Held, KeyCode};

use super::{Toggle, VoiceKeys, show_held, toggle};

/// A key press in our window, before the focused control gets it. Returns
/// whether it was one of these shortcuts; a held key counts once.
pub fn key_down(event: &KeyDownEvent, cx: &mut App) -> bool {
    let m = event.keystroke.modifiers;
    if m.platform || m.function {
        return false;
    }
    let Some(keys) = cx.try_global::<VoiceKeys>() else {
        return false;
    };
    let name = event.keystroke.key.as_str();
    let key = KeyCode::from_key_name(name);
    let picked = keys.picked();
    let held_with = key.map(|key| KeyCombo {
        key,
        ctrl: m.control,
        shift: m.shift,
        alt: m.alt,
    });
    let voice = key.filter(|_| m.control && m.shift && !m.alt);
    let is = |combo: Option<KeyCombo>| combo.is_some() && combo == held_with;
    let (what, leave) = if let Some(key) = voice.filter(|k| Some(*k) == picked.mute) {
        (Toggle::Mute, keys.seen_twice(key))
    } else if let Some(key) = voice.filter(|k| Some(*k) == picked.deafen) {
        (Toggle::Deafen, keys.seen_twice(key))
    } else if is(picked.disconnect) {
        (Toggle::Disconnect, false)
    } else if is(picked.streamer) {
        (Toggle::Streamer, false)
    } else {
        match name {
            "m" if m.control && !m.shift && !m.alt => (Toggle::Mute, false),
            "d" if m.control && !m.shift && !m.alt => (Toggle::Deafen, false),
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

/// The modifiers changed: without Ctrl and Alt no shortcut is down.
pub fn modifiers_changed(now: Modifiers, cx: &mut App) {
    if !now.control && !now.alt {
        key_up(None, cx);
    }
}
