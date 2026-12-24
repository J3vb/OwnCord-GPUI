//! The tabs that are built, what each page shows, and the shared section
//! and row look (UI-15: bordered panels with a caps heading strip; a row is
//! a label and an optional description left, the control right).

use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::settings::registry;
use owncord_ui::theme::Colors;
use owncord_ui::{Key, Text, Theme, focus_ring_in};
use owncord_viewmodel::SettingsTab;

use crate::narrow::narrow;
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
    SettingsTab::StreamerMode,
    SettingsTab::Advanced,
    SettingsTab::Logs,
    SettingsTab::About,
];

/// The tab the user bar's settings button opens.
pub const FIRST: SettingsTab = SettingsTab::Account;

/// The tab shown instead of one about the account while nobody is signed in.
pub const FIRST_SIGNED_OUT: SettingsTab = SettingsTab::Appearance;

/// The number settings drawn as a slider.
pub const SLIDERS: &[&str] = &[
    registry::FONT_SIZE,
    registry::ZOOM,
    registry::SATURATION,
    registry::INPUT_VOLUME,
    registry::OUTPUT_VOLUME,
];

/// One row of a settings page, written once: the page draws it from this
/// and the search finds it by it.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// Its registry key; empty for a line that is not one setting.
    pub key: &'static str,
    /// Its label.
    pub label: Key,
    /// The line under the label, where it is always the same one.
    pub note: Option<Key>,
}

impl Setting {
    /// A row without a fixed note.
    #[must_use]
    pub const fn new(key: &'static str, label: Key) -> Self {
        Self {
            key,
            label,
            note: None,
        }
    }

    /// A row with `note` under its label.
    #[must_use]
    pub const fn noted(key: &'static str, label: Key, note: Key) -> Self {
        Self {
            key,
            label,
            note: Some(note),
        }
    }

    /// The row with `control` at the right.
    pub(crate) fn row(&self, control: impl IntoElement, cx: &App) -> AnyElement {
        let note = self.note.map(|key| Text::new(key).resolve());
        row(self.label, note, control, cx)
    }
}

/// The Voice & video page's rows.
const VOICE_VIDEO: &[Setting] = {
    use crate::microphone as mic;
    use crate::{camera, share};
    &[
        INPUT_DEVICE,
        OUTPUT_DEVICE,
        INPUT_VOLUME,
        OUTPUT_VOLUME,
        mic::INPUT_MODE,
        mic::AUTOMATIC,
        mic::SENSITIVITY,
        mic::NOISE,
        Setting::new(registry::ENHANCED_SUPPRESSION, Key::MicNoise),
        mic::ECHO,
        mic::GAIN,
        camera::DEVICE,
        camera::MIRROR,
        camera::QUALITY,
        camera::AUTO_PLAY,
        camera::FORMAT,
        camera::CARD,
        share::MODE,
        share::QUALITY,
        share::FPS,
        share::CURSOR,
        share::COPY,
    ]
};

pub(crate) const INPUT_DEVICE: Setting =
    Setting::new(registry::INPUT_DEVICE, Key::SettingsInputDevice);
pub(crate) const OUTPUT_DEVICE: Setting =
    Setting::new(registry::OUTPUT_DEVICE, Key::SettingsOutputDevice);
pub(crate) const INPUT_VOLUME: Setting =
    Setting::new(registry::INPUT_VOLUME, Key::SettingsInputVolume);
pub(crate) const OUTPUT_VOLUME: Setting =
    Setting::new(registry::OUTPUT_VOLUME, Key::SettingsOutputVolume);

/// The settings a page shows, with their labels: the search matches them.
pub fn page_settings(tab: SettingsTab) -> &'static [Setting] {
    match tab {
        SettingsTab::Appearance => crate::appearance::SETTINGS,
        SettingsTab::Account => crate::account::SEARCH_LABELS,
        SettingsTab::MyUploads => crate::my_uploads::SEARCH_LABELS,
        SettingsTab::Accessibility => crate::accessibility::SETTINGS,
        SettingsTab::TextImages => crate::text_images::SETTINGS,
        SettingsTab::Notifications => crate::notifications::SEARCH_LABELS,
        SettingsTab::PrivacySafety => {
            const ROWS: &[Setting] = &[
                Setting::new("", Key::StandHeading),
                Setting::new("", Key::StandHistory),
                Setting::new("", Key::StandReports),
                Setting::new("", Key::PrivacyDmHeading),
                Setting::new("", Key::PrivacyAllowDms),
                Setting::new("", Key::PrivacyRequests),
                Setting::new("", Key::PrivacyBlockedHeading),
            ];
            ROWS
        }
        SettingsTab::VoiceVideo => VOICE_VIDEO,
        SettingsTab::Keybinds => crate::voice_keys::SETTINGS,
        SettingsTab::StreamerMode => crate::streamer::SETTINGS,
        SettingsTab::Logs => crate::diagnostics::SEARCH_LABELS,
        SettingsTab::Advanced => crate::advanced::SETTINGS,
        SettingsTab::About => crate::about::SETTINGS,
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
            Key::AppearanceTextSize,
            Key::AppearanceTime,
            Key::OwnThemes,
            Key::OwnThemesDesc,
        ],
        SettingsTab::Accessibility => &[
            Key::AccessMotion,
            Key::AccessReadability,
            Key::AccessTextSize,
            Key::AccessColours,
            Key::AccessChat,
        ],
        SettingsTab::VoiceVideo => &[
            Key::SettingsDevices,
            Key::MicSensitivityHeading,
            Key::MicProcessingHeading,
            Key::CameraHeading,
            Key::ShareHeading,
        ],
        SettingsTab::TextImages => &[Key::ImagesMedia, Key::ImagesChatBar],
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
        SettingsTab::StreamerMode => &[Key::StreamerAuto],
        SettingsTab::Advanced => {
            let games = crate::your_games::TEXTS.iter().copied();
            let notes = page_settings(tab).iter().filter_map(|s| s.note);
            return std::iter::once(Key::AdvancedGeneral)
                .chain(games)
                .chain(notes)
                .collect();
        }
        SettingsTab::Logs => &[
            Key::DiagIntro,
            Key::DiagLimits,
            Key::HelpTitle,
            Key::HelpNote,
            Key::EventLogDesc,
            Key::LogsTechnical,
        ],
        SettingsTab::About => crate::about::TEXTS,
        _ => &[],
    };
    let notes = page_settings(tab).iter().filter_map(|s| s.note);
    texts.iter().copied().chain(notes).collect()
}

/// Whether `tab` matches the search `query`: its name, a text on its page,
/// or a search word of a setting there. An empty query matches all.
pub fn matches(tab: SettingsTab, query: &str) -> bool {
    matches_but(tab, query, |_| false)
}

/// [`matches`] without the texts `left_out` names: this PC's page has not
/// got them.
pub(crate) fn matches_but(tab: SettingsTab, query: &str, left_out: impl Fn(Key) -> bool) -> bool {
    let q = normalized(query);
    if q.is_empty() {
        return true;
    }
    let hit = |key: Key| found_in(&Text::new(key).resolve(), &q);
    let rows = || page_settings(tab).iter().filter(|s| !left_out(s.label));
    let missing: Vec<Key> = (page_settings(tab).iter())
        .filter(|s| left_out(s.label))
        .filter_map(|s| s.note)
        .collect();
    hit(tab_label(tab))
        || rows().any(|s| {
            hit(s.label)
                || registry::find(s.key).is_some_and(|d| d.keywords.iter().any(|w| found_in(w, &q)))
        })
        || (page_texts(tab).into_iter())
            .filter(|key| !left_out(*key) && !missing.contains(key))
            .any(hit)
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
                .when(narrow(cx), |d| {
                    d.flex_wrap().gap_x(px(12.)).gap_y(px(4.)).py(px(4.))
                })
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

/// A row: label and optional description left, `control` right; where that
/// is too narrow, `control` under them.
pub fn row(
    label: impl Into<RowLabel>,
    description: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let under = narrow(cx);
    let texts = div().min_w_0().flex().flex_col();
    let control = div().child(control);
    let row = div().min_h(px(42.)).py(px(8.)).flex();
    let row = if under {
        row.flex_col().gap(px(8.))
    } else {
        row.items_center().gap(t.space.s4)
    };
    row.child(
        texts
            .when(!under, |d| d.flex_1())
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
    .child(if under {
        control.flex().flex_col().items_start()
    } else {
        control.flex_none()
    })
    .into_any_element()
}

/// The options of an On | Off control, on first.
pub const ON_OFF: &[(&str, Key)] = &[("on", Key::SettingOn), ("off", Key::SettingOff)];

/// What a [`segments`] control does with the option picked.
pub type SetSegment = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The ring that shows the keyboard on a segment. The `chosen` one is filled
/// with the accent, which is the ring's own colour in some themes.
fn segment_ring(chosen: bool, c: &Colors) -> Hsla {
    if chosen { c.on_accent } else { c.focus_ring }
}

/// A squared segmented control `settings-<name>` (UI-15): one segment per
/// `options` (id suffix and label) with `chosen` lit. `set` runs with the
/// one picked, by click, Enter or Space; the left and right arrows step to
/// its neighbour and take the focus along. A disabled one shows its value
/// and takes no input. In a narrow window it is as wide as the page, on more
/// lines when it has to.
#[expect(clippy::too_many_arguments, reason = "one drawing helper")]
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
    let fills = narrow(cx);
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
            let ring = focus_ring_in(segment_ring(on, &c));
            div()
                .id(id)
                .debug_selector(move || sel.clone())
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(t.text.sm)
                .map(|d| {
                    if on {
                        d.bg(c.accent).text_color(c.on_accent)
                    } else {
                        // Over the lines between the segments.
                        let d = d.when(fills, |d| d.bg(c.bg_secondary));
                        d.text_color(c.text_muted)
                    }
                })
                .map(|d| {
                    if fills {
                        return d.flex_1();
                    }
                    let d = d.min_w(px(52.));
                    d.when(i > 0, |d| d.border_l_1().border_color(c.border))
                })
                .when(!enabled, |d| d.opacity(0.5))
                .when(enabled, |d| {
                    d.track_focus(focus)
                        .cursor_pointer()
                        .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
                        .when(
                            focus.is_focused(window) && window.last_input_was_keyboard(),
                            |d| d.shadow(ring),
                        )
                        .on_click(move |_, window, cx| click(i, window, cx))
                        .on_key_down(move |ev, window, cx| {
                            let to = match ev.keystroke.key.as_str() {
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
        .when(fills, |d| d.w_full().flex_wrap().gap(px(1.)).bg(c.border))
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

    /// The keyboard is seen on the chosen segment too, which is filled with
    /// the accent: in every theme, also with an accent of the user's.
    #[test]
    fn the_ring_is_never_the_colour_under_it() {
        use owncord_ui::theme::{Adjust, ThemeTokens};
        for (theme, _) in THEME_TILES {
            for accent in [None, Some(0xff_ffff), Some(0x00_c8ff), Some(0x00_0000)] {
                let look = ThemeTokens::for_setting(theme, true).adjusted(Adjust {
                    accent,
                    ..Adjust::default()
                });
                let c = look.colors;
                assert_ne!(segment_ring(true, &c), c.accent, "{theme} {accent:?}");
                assert_ne!(segment_ring(false, &c), c.bg_secondary, "{theme}");
            }
        }
    }

    /// What the app keeps that has no row of its own: set where it is used.
    const NO_ROW: &[&str] = &[
        // Kept with the device picked in the row.
        registry::INPUT_DEVICE_NAME,
        registry::OUTPUT_DEVICE_NAME,
        registry::CAMERA_DEVICE_NAME,
        // The call view's own toggles and the width of its chat.
        registry::CALL_PEOPLE,
        registry::CALL_SELF_CAMERA,
        registry::CALL_STRIP,
        registry::CALL_CHAT,
        registry::CALL_CHAT_WIDTH,
        // The user bar's mute and deafen, and what the keys need to know.
        registry::KEYS_BOUND,
        registry::SELF_MUTED,
        registry::SELF_DEAFENED,
        registry::MUTED_BEFORE_DEAFEN,
        // The forum screen's own buttons.
        registry::FORUM_LAYOUT,
        registry::FORUM_GUIDELINES,
        // Set in the file only, for development servers.
        registry::ALLOW_PLAIN_LOOPBACK,
        // The status menu's choice, and when it was made and ends.
        registry::STATUS,
        registry::STATUS_UNTIL,
        registry::STATUS_CHOSEN,
        // What the first start and an update show once.
        registry::UPDATE_NOTICE,
        registry::SEEN_VERSION,
        registry::FEEDBACK,
    ];

    /// A new setting needs a row on a page, or a place in `NO_ROW`.
    #[test]
    fn every_setting_has_a_row_or_is_kept_state() {
        let rows: Vec<&str> = BUILT
            .iter()
            .flat_map(|t| page_settings(*t))
            .map(|s| s.key)
            .collect();
        let wrong: Vec<&str> = registry::all()
            .iter()
            .map(|d| d.key)
            .filter(|key| rows.contains(key) == NO_ROW.contains(key))
            .collect();
        assert_eq!(wrong, [""; 0]);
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
