//! The settings without a place on a page.

use super::*;

/// What the app keeps for itself: no page has a control for these.
pub(super) fn unlisted() -> [SettingDef; 9] {
    use SettingGroup::{App, Voice};
    use SettingKind::{Bool, Choice, Device, Int, Version};
    [
        def(INPUT_DEVICE_NAME, Voice, Device, text(""), &[]),
        def(OUTPUT_DEVICE_NAME, Voice, Device, text(""), &[]),
        def(CAMERA_DEVICE_NAME, Voice, Device, text(""), &[]),
        def(
            STATUS,
            App,
            Choice(&["online", "idle", "dnd", "invisible"]),
            text("online"),
            &[],
        ),
        def(
            STATUS_UNTIL,
            App,
            Int {
                min: 0,
                max: i64::MAX,
            },
            SettingValue::Int(0),
            &[],
        ),
        def(
            STATUS_CHOSEN,
            App,
            Int {
                min: 0,
                max: i64::MAX,
            },
            SettingValue::Int(0),
            &[],
        ),
        def(UPDATE_NOTICE, App, Bool, SettingValue::Bool(false), &[]),
        def(SEEN_VERSION, App, Version, text(""), &[]),
        def(
            FEEDBACK,
            App,
            Choice(&["none", "due", "done"]),
            text("none"),
            &[],
        ),
    ]
}
