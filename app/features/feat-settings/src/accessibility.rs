//! The Accessibility page: motion, readability, colours and chat, as the
//! current client's tab (J3vb/OwnCord
//! `Client/src/features/settings/AccessibilityTab.ts`). Every change shows
//! in the whole app at once (`owncord-app`'s `appearance`).

use gpui::{AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text, Theme};

use crate::pages::{row, section};
use crate::window::SettingsWindow;

/// The page's settings, for the search.
pub const SETTINGS: &[(&str, Key)] = &[
    (registry::REDUCED_MOTION, Key::AccessReduceMotion),
    (registry::SYNC_OS_MOTION, Key::AccessSyncMotion),
    (registry::HIGH_CONTRAST, Key::AccessHighContrast),
    (registry::LARGE_FONT, Key::AccessLargeFont),
    (registry::UNDERLINE_LINKS, Key::AccessUnderline),
    (registry::SATURATION, Key::AccessSaturation),
    (registry::ROLE_COLORS, Key::AccessRoleColours),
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
    let mut switch = |key: &'static str, label: Key, note: Key| {
        let control = view.switch(key, window, cx);
        row(label, Some(Text::new(note).resolve()), control, cx)
    };
    let reduce = switch(
        registry::REDUCED_MOTION,
        Key::AccessReduceMotion,
        Key::AccessReduceMotionDesc,
    );
    let contrast = switch(
        registry::HIGH_CONTRAST,
        Key::AccessHighContrast,
        Key::AccessHighContrastDesc,
    );
    let large = switch(
        registry::LARGE_FONT,
        Key::AccessLargeFont,
        Key::AccessLargeFontDesc,
    );
    let underline = switch(
        registry::UNDERLINE_LINKS,
        Key::AccessUnderline,
        Key::AccessUnderlineDesc,
    );
    let roles = switch(
        registry::ROLE_COLORS,
        Key::AccessRoleColours,
        Key::AccessRoleColoursDesc,
    );
    let note = sync_note(
        view.switch_on(registry::REDUCED_MOTION),
        view.switch_on(registry::SYNC_OS_MOTION),
        cx.reduce_motion(),
    );
    let sync = view.switch(registry::SYNC_OS_MOTION, window, cx);
    let sync = div()
        .pl(Theme::of(cx).space.s4)
        .child(row(
            Key::AccessSyncMotion,
            Some(Text::new(note).resolve()),
            sync,
            cx,
        ))
        .into_any_element();
    let size = row(
        Key::AccessTextSize,
        Some(Text::new(Key::AccessTextSizeDesc).resolve()),
        view.value(
            "text-size",
            Key::SettingPixels,
            Theme::of(cx).adjust.text_px,
            cx,
        ),
        cx,
    );
    let saturation = row(
        Key::AccessSaturation,
        Some(Text::new(Key::AccessSaturationDesc).resolve()),
        view.slider(registry::SATURATION, Key::SettingPercent, None, cx),
        cx,
    );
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
