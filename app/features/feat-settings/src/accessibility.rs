//! The Accessibility page: motion, readability, colours and chat, as the
//! current client's tab (J3vb/OwnCord
//! `Client/src/features/settings/AccessibilityTab.ts`). Every change shows
//! in the whole app at once (`owncord-app`'s `appearance`).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text, Theme};

use crate::pages::{Setting, row, section};
use crate::window::SettingsWindow;

const REDUCE: Setting = Setting::noted(
    registry::REDUCED_MOTION,
    Key::AccessReduceMotion,
    Key::AccessReduceMotionDesc,
);
/// Its note says what the system asks for.
const SYNC: Setting = Setting::new(registry::SYNC_OS_MOTION, Key::AccessSyncMotion);
const CONTRAST: Setting = Setting::noted(
    registry::HIGH_CONTRAST,
    Key::AccessHighContrast,
    Key::AccessHighContrastDesc,
);
const LARGE: Setting = Setting::noted(
    registry::LARGE_FONT,
    Key::AccessLargeFont,
    Key::AccessLargeFontDesc,
);
const UNDERLINE: Setting = Setting::noted(
    registry::UNDERLINE_LINKS,
    Key::AccessUnderline,
    Key::AccessUnderlineDesc,
);
const SATURATION: Setting = Setting::noted(
    registry::SATURATION,
    Key::AccessSaturation,
    Key::AccessSaturationDesc,
);
const ROLES: Setting = Setting::noted(
    registry::ROLE_COLORS,
    Key::AccessRoleColours,
    Key::AccessRoleColoursDesc,
);
/// Not a setting of its own: the size the two switches above give.
const TEXT_SIZE: Setting = Setting::noted("", Key::AccessTextSize, Key::AccessTextSizeDesc);

/// The page's rows, for the search.
pub const SETTINGS: &[Setting] = &[
    REDUCE, SYNC, CONTRAST, LARGE, UNDERLINE, SATURATION, ROLES, TEXT_SIZE,
];

/// What the row under Reduce motion says: what the system asks for, where
/// that is what decides.
fn sync_note(reduce: bool, sync: bool, reduced_now: bool) -> Key {
    match (reduce, sync, reduced_now) {
        (true, ..) | (_, false, _) => Key::AccessSyncMotionOff,
        (false, true, true) => Key::AccessSyncMotionAsking,
        (false, true, false) => Key::AccessSyncMotionNotAsking,
    }
}

pub(crate) fn page(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let switch = |setting: Setting| setting.row(view.switch(setting.key, window, cx), cx);
    let [reduce, contrast, large, underline, roles] =
        [REDUCE, CONTRAST, LARGE, UNDERLINE, ROLES].map(switch);
    let note = sync_note(
        view.switch_on(registry::REDUCED_MOTION),
        view.switch_on(registry::SYNC_OS_MOTION),
        cx.reduce_motion(),
    );
    let sync = view.switch(registry::SYNC_OS_MOTION, window, cx);
    let sync = div()
        .pl(Theme::of(cx).space.s4)
        .child(row(SYNC.label, Some(Text::new(note).resolve()), sync, cx))
        .into_any_element();
    let drawn = Theme::of(cx).adjust.text_px;
    let size = view.value("text-size", Key::SettingPixels, drawn, cx);
    let size = TEXT_SIZE.row(size, cx);
    let saturation = view.slider(SATURATION.key, Key::SettingPercent, None, cx);
    let saturation = SATURATION.row(saturation, cx);
    vec![
        section(Key::AccessMotion, [reduce, sync], cx),
        section(
            Key::AccessReadability,
            [contrast, large, size, underline],
            cx,
        ),
        section(Key::AccessColours, [saturation], cx),
        section(Key::AccessChat, [roles], cx),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sync_row_says_what_the_system_asks_only_when_it_decides() {
        assert_eq!(sync_note(false, true, true), Key::AccessSyncMotionAsking);
        assert_eq!(
            sync_note(false, true, false),
            Key::AccessSyncMotionNotAsking
        );
        for reduced in [false, true] {
            assert_eq!(sync_note(true, true, reduced), Key::AccessSyncMotionOff);
            assert_eq!(sync_note(false, false, reduced), Key::AccessSyncMotionOff);
        }
    }
}
