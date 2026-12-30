//! The voice panel's switch of strong noise suppression.

use super::*;

fn strong(c: &Call) -> Option<SettingValue> {
    c.store.get(registry::ENHANCED_SUPPRESSION)
}

/// A press turns the setting over; with noise suppression off there is
/// nothing to make stronger.
#[gpui::test]
fn the_noise_button_turns_the_strong_kind_over(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    let (before, turned) = match strong(&c) {
        Some(SettingValue::Bool(on)) => {
            (Some(SettingValue::Bool(on)), Some(SettingValue::Bool(!on)))
        }
        other => panic!("{other:?}"),
    };
    c.click("voice-noise");
    assert_eq!(strong(&c), turned);
    c.click("voice-noise");
    assert_eq!(strong(&c), before);

    let off = SettingValue::Bool(false);
    c.store.set(registry::NOISE_SUPPRESSION, off).unwrap();
    c.vcx.run_until_parked();
    c.click("voice-noise");
    assert_eq!(strong(&c), before, "noise suppression is off");
}
