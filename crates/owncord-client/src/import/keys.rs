//! The keys picked for actions in the current client (its `keybinds`
//! preference, `Client/src/lib/prefs/keybinds.ts`).

use serde_json::Value;

use crate::keybinds::{KeyAction, KeyCombo};
use crate::platform::global_keys::KeyCode;
use crate::settings::SettingValue;

/// The settings for the saved preference: a key, or none where the user
/// removed it. An entry this app cannot use keeps the key it has at first.
pub(super) fn map(saved: Option<Value>) -> Vec<(&'static str, SettingValue)> {
    let Some(saved) = saved else {
        return Vec::new();
    };
    if saved.get("v").and_then(Value::as_i64) != Some(1) {
        return Vec::new();
    }
    let Some(bindings) = saved.get("bindings") else {
        return Vec::new();
    };
    KeyAction::ALL
        .into_iter()
        .filter_map(|action| {
            let code = match bindings.get(action.current_id())? {
                Value::Null => 0,
                combo => read(combo)?.code(),
            };
            Some((action.setting(), SettingValue::Int(code)))
        })
        .collect()
}

fn read(combo: &Value) -> Option<KeyCombo> {
    let held = |name: &str| combo.get(name)?.as_bool();
    let vk = i32::try_from(combo.get("vk")?.as_i64()?).ok()?;
    let combo = KeyCombo {
        key: KeyCode::shortcut(vk)?,
        ctrl: held("ctrl")?,
        shift: held("shift")?,
        alt: held("alt")?,
    };
    // A window here hears Shift with a digit as the sign above it (G-980).
    (!(combo.shift && u8::try_from(vk).is_ok_and(|k| k.is_ascii_digit()))).then_some(combo)
}
