#![allow(clippy::unwrap_used, reason = "G-071: helpers are not #[test] fns")]

use super::*;
use crate::settings::SettingValue;

fn key(name: &str) -> KeyCode {
    KeyCode::from_key_name(name).unwrap()
}

fn combo(mods: &str, name: &str) -> KeyCombo {
    KeyCombo {
        key: key(name),
        ctrl: mods.contains('c'),
        shift: mods.contains('s'),
        alt: mods.contains('a'),
    }
}

fn store(values: &[(&'static str, i64)]) -> SettingsStore {
    let store = SettingsStore::new();
    for (name, value) in values {
        store.set(name, SettingValue::Int(*value)).unwrap();
    }
    store
}

#[test]
fn a_code_keeps_the_modifiers_and_an_old_one_means_ctrl_shift() {
    let pick = combo("a", "pageup");
    assert_eq!(KeyCombo::from_code(pick.code()), Some(pick));
    assert_eq!(pick.keystroke(), "alt-pageup");
    assert_eq!(combo("cs", "v").keystroke(), "ctrl-shift-v");
    assert_eq!(combo("cs", "v").label(), "Ctrl + Shift + V");
    assert_eq!(KeyCombo::from_code(0x4C), Some(combo("cs", "l")));
    assert_eq!(KeyCombo::from_code(0), None);
    assert_eq!(KeyCombo::from_code(MAX_CODE + 1), None);
}

#[test]
fn the_keys_at_first_are_the_current_clients() {
    let keys = Keys::load(&store(&[]));
    let shown = KeyAction::ALL.map(|a| keys.of(a).map(KeyCombo::label));
    let want = [
        Some("Ctrl + Shift + V"),
        None,
        None,
        None,
        Some("Ctrl + F"),
        Some("Ctrl + Shift + U"),
        Some("Ctrl + E"),
        Some("Ctrl + G"),
    ];
    assert_eq!(shown, want.map(|k| k.map(str::to_owned)));
}

#[test]
fn what_cannot_be_a_key_says_why() {
    let keys = Keys::load(&store(&[(registry::PUSH_TO_TALK_KEY, 0x78)]));
    let why = |mods, name| keys.refusal(KeyAction::Disconnect, combo(mods, name));
    assert_eq!(why("", "l"), Some(Refusal::NeedsModifier));
    assert_eq!(why("s", "l"), Some(Refusal::NeedsModifier));
    assert_eq!(why("", "f7"), None);
    assert_eq!(why("ca", "l"), Some(Refusal::Reserved));
    assert_eq!(why("c", "c"), Some(Refusal::Reserved));
    assert_eq!(why("c", "k"), Some(Refusal::Fixed));
    assert_eq!(why("a", "up"), Some(Refusal::Fixed));
    assert_eq!(why("c", "f9"), Some(Refusal::PushToTalk));
    assert_eq!(why("cs", "m"), Some(Refusal::UsedBy(Holder::Mute)));
    assert_eq!(
        why("c", "f"),
        Some(Refusal::UsedBy(Holder::Action(KeyAction::Search)))
    );
    assert_eq!(why("c", "l"), None);
}

#[test]
fn mute_and_deafen_do_not_take_a_key_that_is_in_use() {
    let keys = Keys::load(&store(&[]));
    let why = |name| keys.global_refusal(Holder::Mute, key(name));
    assert_eq!(why("m"), None);
    assert_eq!(why("d"), Some(Refusal::UsedBy(Holder::Deafen)));
    assert_eq!(
        why("v"),
        Some(Refusal::UsedBy(Holder::Action(KeyAction::Camera)))
    );
    assert_eq!(why("z"), Some(Refusal::Fixed));
    assert_eq!(
        keys.talk_holder(key("v")),
        Some(Holder::Action(KeyAction::Camera))
    );
    assert_eq!(keys.talk_holder(key("m")), Some(Holder::Mute));
    assert_eq!(keys.talk_holder(key("f9")), None);
}

/// Edge case: an edited file gives two actions one key, or a key to an
/// action that another has at first.
#[test]
fn of_two_actions_with_one_key_only_one_keeps_it() {
    let pick = combo("c", "e").code();
    let keys = Keys::load(&store(&[(registry::DISCONNECT_KEY, pick)]));
    assert_eq!(keys.of(KeyAction::Disconnect), Some(combo("c", "e")));
    assert_eq!(keys.of(KeyAction::Emoji), None);

    let keys = Keys::load(&store(&[
        (registry::DISCONNECT_KEY, pick),
        (registry::STREAMER_KEY, pick),
    ]));
    assert_eq!(keys.of(KeyAction::Disconnect), Some(combo("c", "e")));
    assert_eq!(keys.of(KeyAction::Streamer), None);

    let refused = combo("", "l").code();
    let keys = Keys::load(&store(&[(registry::SEARCH_KEY, refused)]));
    assert_eq!(keys.of(KeyAction::Search), KeyAction::Search.first());
}
