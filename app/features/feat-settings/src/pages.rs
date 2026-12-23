//! The tabs that are built, what each page shows, and the shared section
//! and row look (UI-15: bordered panels with a caps heading strip; a row is
//! a label and an optional description left, the control right).

use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::SettingsTab;

use crate::search::{found_in, marked, normalized};

/// A tab's label.
pub fn tab_label(tab: SettingsTab) -> Key {
    match tab {
        SettingsTab::Account => Key::TabAccount,
        SettingsTab::PrivacySafety => Key::TabPrivacySafety,
        SettingsTab::MyUploads => Key::TabMyUploads,
        SettingsTab::Appearance => Key::TabAppearance,
        SettingsTab::Accessibility => Key::TabAccessibility,
        SettingsTab::VoiceVideo => Key::TabVoiceVideo,
        SettingsTab::TextImages => Key::TabTextImages,
        SettingsTab::Notifications => Key::TabNotifications,
        SettingsTab::Keybinds => Key::TabKeybinds,
        SettingsTab::StreamerMode => Key::TabStreamerMode,
        SettingsTab::Advanced => Key::TabAdvanced,
        SettingsTab::Logs => Key::TabLogs,
        SettingsTab::About => Key::TabAbout,
    }
}

/// The tabs whose page works, in nav order. A tab joins this list with
/// its page (no dead UI).
pub const BUILT: &[SettingsTab] = &[
    SettingsTab::Account,
    SettingsTab::PrivacySafety,
    SettingsTab::MyUploads,
    SettingsTab::Appearance,
    SettingsTab::Accessibility,
    SettingsTab::VoiceVideo,
    SettingsTab::TextImages,
    SettingsTab::Notifications,
    SettingsTab::Keybinds,
    SettingsTab::Advanced,
    SettingsTab::Logs,
    SettingsTab::About,
];

/// The tab the user bar's settings button opens.
pub const FIRST: SettingsTab = SettingsTab::Account;

/// The number settings drawn as a slider.
pub const SLIDERS: &[&str] = &[
    registry::FONT_SIZE,
    registry::ZOOM,
    registry::SATURATION,
    registry::INPUT_VOLUME,
    registry::OUTPUT_VOLUME,
];

/// The Advanced page's switches: key, label and description.
pub const ADVANCED_SWITCHES: [(&str, Key, Key); 2] = [
    (
        registry::DEVELOPER_MODE,
        Key::DeveloperMode,
        Key::DeveloperModeDesc,
    ),
    (
        registry::CLOSE_TO_TRAY,
        Key::CloseToTray,
        Key::CloseToTrayDesc,
    ),
];

/// The settings a page shows, with their labels: the search matches them.
pub fn page_settings(tab: SettingsTab) -> &'static [(&'static str, Key)] {
    match tab {
        SettingsTab::Appearance => crate::appearance::SETTINGS,
        SettingsTab::Account => crate::account::SEARCH_LABELS,
        SettingsTab::MyUploads => crate::my_uploads::SEARCH_LABELS,
        SettingsTab::Accessibility => crate::accessibility::SETTINGS,
        SettingsTab::TextImages => crate::text_images::SETTINGS,
        SettingsTab::Notifications => crate::notifications::SEARCH_LABELS,
        SettingsTab::PrivacySafety => &[
            ("", Key::PrivacyDmHeading),
            ("", Key::PrivacyAllowDms),
            ("", Key::PrivacyRequests),
            ("", Key::PrivacyBlockedHeading),
        ],
        SettingsTab::VoiceVideo => &[
            (registry::INPUT_DEVICE, Key::SettingsInputDevice),
            (registry::OUTPUT_DEVICE, Key::SettingsOutputDevice),
            (registry::INPUT_VOLUME, Key::SettingsInputVolume),
            (registry::OUTPUT_VOLUME, Key::SettingsOutputVolume),
            (registry::INPUT_MODE, Key::MicInputMode),
            (registry::AUTO_SENSITIVITY, Key::MicSensitivity),
            (registry::SENSITIVITY, Key::MicSensitivity),
            (registry::NOISE_SUPPRESSION, Key::MicNoise),
            (registry::ENHANCED_SUPPRESSION, Key::MicNoise),
            (registry::ECHO_CANCELLATION, Key::MicEcho),
            (registry::AUTO_GAIN, Key::MicAutoGain),
            (registry::CAMERA_DEVICE, Key::CameraDevice),
            (registry::MIRROR_CAMERA, Key::CameraMirror),
            (registry::CAMERA_QUALITY, Key::CameraQuality),
            (registry::AUTO_PLAY_CAMERAS, Key::CameraAutoPlay),
            (registry::VIDEO_FORMAT, Key::VideoFormat),
            (registry::GRAPHICS_CARD, Key::GraphicsCard),
        ],
        SettingsTab::Keybinds => crate::voice_keys::SETTINGS,
        SettingsTab::Logs => crate::diagnostics::SEARCH_LABELS,
        SettingsTab::Advanced => &[
            (registry::DEVELOPER_MODE, Key::DeveloperMode),
            (registry::CLOSE_TO_TRAY, Key::CloseToTray),
            ("", Key::StorageHeading),
            ("", Key::ClearImages),
            ("", Key::ClearLogs),
            ("", Key::ClearAll),
        ],
        _ => &[],
    }
}

/// The headings, notes and other fixed lines a page shows beside the labels
/// of [`page_settings`]: the search matches them too. What only shows in
/// some state is left out.
#[must_use]
pub fn page_texts(tab: SettingsTab) -> Vec<Key> {
    let texts: &[Key] = match tab {
        SettingsTab::Account => &[
            Key::AccountSecurityHeading,
            Key::StatusHeading,
            Key::StatusShowMeAsNote,
            Key::RetentionHeading,
            Key::AccountDeleteHeading,
            Key::AccountDeleteAbout,
        ],
        SettingsTab::Notifications => crate::notifications::SEARCH_NOTES,
        SettingsTab::PrivacySafety => &[
            Key::PrivacyAllowDmsDesc,
            Key::PrivacyRequestsDesc,
            Key::PrivacyBlockedDesc,
        ],
        SettingsTab::Appearance => &[
            Key::AppearancePreview,
            Key::AppearanceAccentDesc,
            Key::AppearanceTextSize,
            Key::AppearanceZoomDesc,
            Key::AppearanceDensityDesc,
            Key::AppearanceTime,
            Key::AppearanceClockDesc,
            Key::AppearanceDateDesc,
        ],
        SettingsTab::Accessibility => &[
            Key::AccessMotion,
            Key::AccessReduceMotionDesc,
            Key::AccessReadability,
            Key::AccessHighContrastDesc,
            Key::AccessLargeFontDesc,
            Key::AccessTextSize,
            Key::AccessTextSizeDesc,
            Key::AccessUnderlineDesc,
            Key::AccessColours,
            Key::AccessSaturationDesc,
            Key::AccessChat,
            Key::AccessRoleColoursDesc,
        ],
        SettingsTab::VoiceVideo => &[
            Key::SettingsDevices,
            Key::MicInputModeDesc,
            Key::MicSensitivityHeading,
            Key::MicSensitivityDesc,
            Key::MicProcessingHeading,
            Key::MicNoiseDesc,
            Key::MicEchoDesc,
            Key::MicAutoGainDesc,
            Key::CameraHeading,
            Key::CameraMirrorDesc,
            Key::CameraAutoPlayDesc,
            Key::VideoFormatDesc,
        ],
        SettingsTab::TextImages => &[
            Key::ImagesMedia,
            Key::ImagesLinkPreviewDesc,
            Key::ImagesEmbedsDesc,
            Key::ImagesInlineDesc,
            Key::ImagesAnimateDesc,
            Key::ImagesResetDesc,
        ],
        SettingsTab::Keybinds => {
            return crate::keybinds::GROUPS
                .iter()
                .flat_map(|g| {
                    let rows = g.rows.iter().flat_map(|r| [Some(r.label), r.note]);
                    std::iter::once(g.title).chain(rows.flatten())
                })
                .chain(crate::voice_keys::TEXTS.iter().copied())
                .collect();
        }
        SettingsTab::Advanced => &[
            Key::AdvancedGeneral,
            Key::DeveloperModeDesc,
            Key::CloseToTrayDesc,
            Key::ClearImagesDesc,
            Key::ClearLogsDesc,
            Key::ClearAllDesc,
        ],
        SettingsTab::Logs => &[
            Key::DiagIntro,
            Key::DiagLimits,
            Key::HelpTitle,
            Key::HelpNote,
            Key::EventLogDesc,
            Key::LogsTechnical,
        ],
        SettingsTab::About => &[
            Key::SettingsAboutApp,
            Key::SettingsAboutVersion,
            Key::SettingsAboutLicence,
        ],
        _ => &[],
    };
    texts.to_vec()
}

/// Whether `tab` matches the search `query`: its name, a text on its page,
/// or a search word of a setting there. An empty query matches all.
pub fn matches(tab: SettingsTab, query: &str) -> bool {
    let q = normalized(query);
    if q.is_empty() {
        return true;
    }
    let hit = |key: Key| found_in(&Text::new(key).resolve(), &q);
    hit(tab_label(tab))
        || page_settings(tab).iter().any(|(key, label)| {
            hit(*label)
                || registry::find(key).is_some_and(|d| d.keywords.iter().any(|w| found_in(w, &q)))
        })
        || page_texts(tab).into_iter().any(hit)
}

/// The theme tiles in the current client's order: each palette, then
/// the one that follows the computer.
pub const THEME_TILES: &[(&str, Key)] = &[
    ("dark", Key::ThemeDark),
    ("neon-glow", Key::ThemeNeonGlow),
    ("midnight", Key::ThemeMidnight),
    ("gunmetal", Key::ThemeGunmetal),
    ("light", Key::ThemeLight),
    ("system", Key::ThemeSystem),
];

/// A bordered section with a caps heading strip.
pub fn section(title: Key, rows: impl IntoIterator<Item = AnyElement>, cx: &App) -> AnyElement {
    section_with(title, None, rows, cx)
}

/// [`section`] with `aside` at the right end of its heading strip.
pub fn section_with(
    title: Key,
    aside: Option<AnyElement>,
    rows: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let rows: Vec<AnyElement> = rows.into_iter().collect();
    let count = rows.len();
    div()
        .mb(px(14.))
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.sm)
        .bg(c.bg_secondary)
        .child(
            div()
                .min_h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(c.border)
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(marked(Text::new(title).resolve().to_uppercase().into(), cx))
                .children(aside),
        )
        .child(
            div()
                .px(px(12.))
                .py(px(4.))
                .children(rows.into_iter().enumerate().map(move |(i, r)| {
                    div()
                        .when(i + 1 < count, |d| d.border_b_1().border_color(c.border))
                        .child(r)
                })),
        )
        .into_any_element()
}

/// A key chip, as the title bar's Esc chip.
pub fn key_chip(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xxs)
        .text_color(c.text_muted)
        .child(text.into())
        .into_any_element()
}

/// A row's label: app text, or text with a name in it.
pub struct RowLabel(SharedString);

impl From<Key> for RowLabel {
    fn from(key: Key) -> Self {
        Self(Text::new(key).resolve())
    }
}

impl From<SharedString> for RowLabel {
    fn from(text: SharedString) -> Self {
        Self(text)
    }
}

/// A row: label and optional description left, `control` right.
pub fn row(
    label: impl Into<RowLabel>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .min_h(px(42.))
        .py(px(8.))
        .flex()
        .items_center()
        .gap(t.space.s4)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(t.text.sm)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_normal)
                        .child(marked(label.into().0, cx)),
                )
                .children(description.map(|d| {
                    div()
                        .mt(px(2.))
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(marked(d, cx))
                })),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// The options of an On | Off control, on first.
pub const ON_OFF: &[(&str, Key)] = &[("on", Key::SettingOn), ("off", Key::SettingOff)];

/// What a [`segments`] control does with the option picked.
pub type SetSegment = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A squared segmented control `settings-<name>` (UI-15): one segment per
/// `options` (id suffix and label) with `chosen` lit. `set` runs with the
/// one picked, by click, Enter or Space; the left and right arrows step to
/// its neighbour and take the focus along. A disabled one shows its value
/// and takes no input.
#[allow(clippy::too_many_arguments, reason = "one drawing helper")]
pub fn segments(
    name: &str,
    options: &[(&'static str, Key)],
    focus: &[FocusHandle],
    chosen: usize,
    enabled: bool,
    set: SetSegment,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let count = options.len();
    let focuses: Rc<[FocusHandle]> = focus.into();
    let segments = options
        .iter()
        .zip(focus)
        .enumerate()
        .map(|(i, (&(suffix, label), focus))| {
            let on = i == chosen;
            let id = SharedString::from(format!("settings-{name}-{suffix}"));
            let sel = id.to_string();
            let (click, keys) = (Rc::clone(&set), Rc::clone(&set));
            let stops = Rc::clone(&focuses);
            div()
                .id(id)
                .debug_selector(move || sel.clone())
                .min_w(px(52.))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(t.text.sm)
                .when(i > 0, |d| d.border_l_1().border_color(c.border))
                .map(|d| {
                    if on {
                        d.bg(c.accent).text_color(c.on_accent)
                    } else {
                        d.text_color(c.text_muted)
                    }
                })
                .when(!enabled, |d| d.opacity(0.5))
                .when(enabled, |d| {
                    d.track_focus(focus)
                        .cursor_pointer()
                        .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                        .when(focus.is_focused(window), |d| {
                            d.border_1().border_color(c.focus_ring)
                        })
                        .on_click(move |_, window, cx| click(i, window, cx))
                        .on_key_down(move |ev, window, cx| {
                            let to = match ev.keystroke.key.as_str() {
                                "enter" | "space" => i,
                                "left" => (chosen + count - 1) % count,
                                "right" => (chosen + 1) % count,
                                _ => return,
                            };
                            keys(to, window, cx);
                            if let Some(stop) = stops.get(to) {
                                window.focus(stop, cx);
                            }
                            cx.stop_propagation();
                        })
                })
                .child(Text::new(label).resolve())
        });
    div()
        .flex()
        .overflow_hidden()
        .border_1()
        .border_color(c.border)
        .children(segments)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_finds_tabs_by_name_and_by_setting() {
        assert!(matches(SettingsTab::VoiceVideo, ""));
        assert!(matches(SettingsTab::VoiceVideo, "voice"));
        assert!(matches(SettingsTab::VoiceVideo, "Output DEVICE"));
        assert!(
            matches(SettingsTab::VoiceVideo, "headphones"),
            "a search word"
        );
        assert!(!matches(SettingsTab::About, "headphones"));
        assert!(matches(SettingsTab::About, "about"));
        assert!(matches(SettingsTab::Appearance, "theme"));
        assert!(matches(SettingsTab::Keybinds, "channel"));
        assert!(matches(SettingsTab::Accessibility, "contrast"));
        assert!(matches(SettingsTab::Account, "banner"));
        assert!(matches(SettingsTab::Account, "two-factor"));
        assert!(matches(SettingsTab::MyUploads, "your files"));
        assert!(matches(SettingsTab::Keybinds, "message box"), "a note");
        assert!(matches(SettingsTab::About, "licence"));
    }

    #[test]
    fn built_tabs_keep_nav_order_and_the_first_is_built() {
        let order: Vec<usize> = BUILT
            .iter()
            .map(|t| SettingsTab::ALL.iter().position(|x| x == t).unwrap())
            .collect();
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        assert!(BUILT.contains(&FIRST));
    }

    #[test]
    fn every_registry_theme_has_a_tile() {
        let mut tiles: Vec<&str> = THEME_TILES.iter().map(|(v, _)| *v).collect();
        let mut themes = registry::THEMES.to_vec();
        tiles.sort_unstable();
        themes.sort_unstable();
        assert_eq!(tiles, themes);
    }
}
