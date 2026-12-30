//! Every row of the Keybinds page that reads the keymap has a key once the
//! app's features have bound theirs: a renamed or unbound action fails here
//! instead of silently dropping its row from the page. And a key the user
//! picks takes the place of the first one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use feat_settings::keybinds::{GROUPS, Keys, chips};
use gpui::{App, TestAppContext};
use owncord_client::keybinds::{KeyAction, KeyCombo};
use owncord_client::platform::global_keys::KeyCode;
use owncord_client::settings::registry;
use owncord_client::{SettingValue, SettingsStore};
use owncord_ui::Text;

fn bind_all(cx: &mut App) {
    owncord_ui::overlay::bind_keys(cx);
    owncord_app::window::zoom::bind_keys(cx);
    owncord_app::follow::theme_keep::bind_keys(cx);
    feat_chat::actions::bind_keys(cx);
    feat_settings::actions::bind_keys(cx);
    feat_voice_ui::bind_keys(cx);
}

#[gpui::test]
fn every_keybinds_row_has_a_key_in_the_app(cx: &mut TestAppContext) {
    cx.update(|cx| {
        bind_all(cx);
        for group in GROUPS {
            for row in group.rows {
                if matches!(row.keys, Keys::Chosen(_) | Keys::Mute | Keys::Deafen) {
                    continue;
                }
                assert!(
                    !chips(row.keys, cx).is_empty(),
                    "{} has no key",
                    Text::new(row.label).resolve()
                );
            }
        }
    });
}

#[gpui::test]
fn a_picked_key_takes_the_place_of_the_first_one(cx: &mut TestAppContext) {
    let store = SettingsStore::new();
    let pick = KeyCombo {
        key: KeyCode::from_key_name("l").unwrap(),
        ctrl: false,
        shift: false,
        alt: true,
    };
    for (key, value) in [
        (KeyAction::Search.setting(), pick.code()),
        (registry::EMOJI_KEY, 0),
    ] {
        store.set(key, SettingValue::Int(value)).unwrap();
    }
    cx.update(|cx| {
        bind_all(cx);
        let search = Keys::Bound(&["chat::FocusMessageSearch"]);
        let emoji = Keys::Bound(&["chat::OpenEmoji"]);
        assert_eq!(chips(search, cx), ["Ctrl + F"]);
        let keys = owncord_client::keybinds::Keys::load(&store);
        feat_chat::actions::rebind(&keys, cx);
        feat_voice_ui::rebind(&keys, cx);
        assert_eq!(chips(search, cx), ["Alt + L"]);
        assert!(chips(emoji, cx).is_empty());
        let switcher = Keys::Bound(&["chat::FocusSearch"]);
        assert_eq!(chips(switcher, cx), ["Ctrl + K"], "the others stay");
    });
}
