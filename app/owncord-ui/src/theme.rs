//! Theme tokens (section 10.4) and the built-in themes: Dark, Neon Glow,
//! Midnight, Gunmetal and Light (the palettes are in `palettes.rs`).
//!
//! Values ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/styles/tokens.css` (spacing, radii, type scale, layout,
//! status colours and the defaults Gunmetal does not override),
//! `Client/src/lib/prefs/themes.ts` (`THEMES.gunmetal`, the surfaces and
//! text colours) and `Client/src/styles/theme-gunmetal.css` (the accent
//! block). Gunmetal is the default theme of new installs there and here.

mod adjust;
mod contrast;
mod marks;
mod over_picture;
mod own;
mod palettes;

pub use adjust::{Adjust, BASE_TEXT_PX, Density, LARGE_TEXT_PX};
pub use over_picture::{over_picture, over_picture_button};
pub use own::{OWN_THEME, PICKED, follows, to_hex};

use gpui::{App, Global, Hsla, Pixels, Rgba, Size, px, rgb, rgba};

/// Semantic colours. Names follow the current client's CSS custom
/// properties (`--bg-primary` is `bg_primary`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    /// Main pane surface.
    pub bg_primary: Hsla,
    /// Sidebars and panels.
    pub bg_secondary: Hsla,
    /// Window frame, top and bottom bars.
    pub bg_tertiary: Hsla,
    /// Inputs.
    pub bg_input: Hsla,
    /// Hovered rows.
    pub bg_hover: Hsla,
    /// Selected rows.
    pub bg_active: Hsla,
    /// Scrim behind dialogs.
    pub bg_overlay: Hsla,
    /// Translucent hover over any surface.
    pub modifier_hover: Hsla,
    /// Translucent pressed state.
    pub modifier_active: Hsla,
    /// Translucent selected state.
    pub modifier_selected: Hsla,
    /// Decorative separators.
    pub border: Hsla,
    /// Stronger separators, hovered input edges.
    pub border_strong: Hsla,
    /// Edge of an input or other control (>= 3:1).
    pub border_control: Hsla,
    /// Body text.
    pub text_normal: Hsla,
    /// Secondary text (>= 4.5:1).
    pub text_muted: Hsla,
    /// Headings of lists, muted channels, times (>= 4.5:1 on the surfaces,
    /// not on a hovered or selected row).
    pub text_faint: Hsla,
    /// What says nothing by itself, such as the icon in the place of a
    /// picture that loads. Never words.
    pub text_micro: Hsla,
    /// Headings.
    pub header_primary: Hsla,
    /// Sub-headings.
    pub header_secondary: Hsla,
    /// Channel glyphs.
    pub channel_icon: Hsla,
    /// Links.
    pub text_link: Hsla,
    /// Icon buttons at rest.
    pub interactive_normal: Hsla,
    /// Icon buttons hovered.
    pub interactive_hover: Hsla,
    /// Icon buttons pressed or selected.
    pub interactive_active: Hsla,
    /// Muted channels and disabled icons.
    pub interactive_muted: Hsla,
    /// Accent fill.
    pub accent: Hsla,
    /// Accent hovered.
    pub accent_hover: Hsla,
    /// Accent pressed.
    pub accent_active: Hsla,
    /// Text on an accent fill.
    pub on_accent: Hsla,
    /// The accent used as text.
    pub accent_text: Hsla,
    /// Every focus indicator.
    pub focus_ring: Hsla,
    /// Text on saturated fills that are the same in every theme (avatars).
    pub on_fill: Hsla,
    /// Online, connected.
    pub green: Hsla,
    /// Idle, warnings.
    pub yellow: Hsla,
    /// Do not disturb, unread badges.
    pub red: Hsla,
    /// The fill of a button that joins or accepts (`--success-fill`).
    pub success_fill: Hsla,
    /// Destructive button fill.
    pub danger_fill: Hsla,
    /// Destructive button hovered.
    pub danger_fill_hover: Hsla,
    /// Positive text.
    pub text_positive: Hsla,
    /// Warning text.
    pub text_warning: Hsla,
    /// Error text.
    pub text_danger: Hsla,
    /// Scrollbar thumb.
    pub scrollbar_thumb: Hsla,
}

/// The contrast of two colours.
#[cfg(test)]
pub(crate) fn contrast_of(a: Hsla, b: Hsla) -> f64 {
    contrast::ratio(contrast::rgb8(a), contrast::rgb8(b))
}

/// The 4 px spacing scale (`--space-1` .. `--space-8`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    /// 4 px.
    pub s1: Pixels,
    /// 8 px.
    pub s2: Pixels,
    /// 12 px.
    pub s3: Pixels,
    /// 16 px.
    pub s4: Pixels,
    /// 20 px.
    pub s5: Pixels,
    /// 24 px.
    pub s6: Pixels,
    /// 32 px.
    pub s8: Pixels,
}

/// Corner radii (`--radius-sm` .. `--radius-pill`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Radii {
    /// 3 px: the panels of the main window (`--deck-radius`).
    pub panel: Pixels,
    /// 4 px.
    pub sm: Pixels,
    /// 8 px.
    pub md: Pixels,
    /// 12 px.
    pub lg: Pixels,
    /// Fully rounded.
    pub pill: Pixels,
}

/// The type scale at the default 16 px text size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontSizes {
    /// 10 px.
    pub xxs: Pixels,
    /// 12 px.
    pub xs: Pixels,
    /// 13 px.
    pub sm: Pixels,
    /// 14 px.
    pub md: Pixels,
    /// 16 px.
    pub lg: Pixels,
    /// 20 px.
    pub xl: Pixels,
    /// 24 px.
    pub xxl: Pixels,
    /// 28 px.
    pub display: Pixels,
}

/// Fixed layout sizes of the shell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// The top bar's first row: name, search, window buttons
    /// (`--deck-top-min`).
    pub top_bar_height: Pixels,
    /// Its second row, with the server tabs (`.deck-server-tabs`).
    pub tab_row_height: Pixels,
    /// The space around the panels and between them (`--deck-gap`).
    pub frame_gap: Pixels,
    /// Left sidebar (`.unified-sidebar` in `sidebar.css`).
    pub sidebar_width: Pixels,
    /// Right member list (`--sidebar-width`).
    pub member_list_width: Pixels,
    /// Channel and server headers (`--header-height`).
    pub header_height: Pixels,
    /// The bottom bar with the user bar and DM tabs (`--deck-status-min`).
    pub bottom_bar_height: Pixels,
    /// Message avatar (`--avatar-size`).
    pub avatar_size: Pixels,
    /// Left edge of message text (`--message-content-left`).
    pub message_content_left: Pixels,
    /// Right padding of message rows (`--message-content-right`).
    pub message_content_right: Pixels,
    /// Space above the first row of a group (`--message-group-spacing`).
    pub message_group_spacing: Pixels,
    /// Sign-in form width (`.form-container` max-width).
    pub form_width: Pixels,
}

/// Below this window width there are no DM tabs and no popup.
pub const DM_POPUP_FROM: Pixels = px(800.);
/// The least height of the panel of a DM's call that has the tiles.
pub const DM_TILES_H: Pixels = px(160.);
/// What that panel leaves to the header, the composer and a few messages.
const DM_CHAT_H: Pixels = px(250.);

impl Layout {
    /// Whether a window of `size` has no row for the server tabs: a button in
    /// the first row lists them there (`Client/src/styles/app/server-tabs.css`,
    /// the fold).
    #[must_use]
    pub fn folds_tabs(size: Size<Pixels>) -> bool {
        size.width <= px(640.) || size.height <= px(499.)
    }

    /// The height above the panels in a window of `size`: the top bar and
    /// the gap.
    #[must_use]
    pub fn above_panels(&self, size: Size<Pixels>) -> Pixels {
        let tabs = if Self::folds_tabs(size) {
            Pixels::ZERO
        } else {
            self.tab_row_height
        };
        self.top_bar_height + tabs + self.frame_gap
    }

    /// The height that the panel of a DM's call may have in a window of `size`:
    /// what the header, the composer and a few messages leave.
    #[must_use]
    pub fn dm_call_room(&self, size: Size<Pixels>) -> Pixels {
        size.height - self.above_panels(size) - self.below_panels() - DM_CHAT_H
    }

    /// Whether the tiles of a DM's call have room in a window of `size`: in the
    /// `popup`, or above the main pane's messages.
    #[must_use]
    pub fn fits_dm_tiles(&self, popup: bool, size: Size<Pixels>) -> bool {
        if popup {
            size.width >= DM_POPUP_FROM
        } else {
            self.dm_call_room(size) >= DM_TILES_H
        }
    }

    /// The height under the panels: the gap and the bottom bar.
    #[must_use]
    pub fn below_panels(&self) -> Pixels {
        self.frame_gap + self.bottom_bar_height
    }
}

/// Every token of one theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    /// Theme name as stored in settings; [`OWN_THEME`] for the user's own.
    pub name: &'static str,
    /// The theme's accent, before the user's accent setting.
    pub own_accent: Hsla,
    /// Colours.
    pub colors: Colors,
    /// Spacing.
    pub space: Spacing,
    /// Radii.
    pub radius: Radii,
    /// Type scale.
    pub text: FontSizes,
    /// Shell sizes.
    pub layout: Layout,
    /// The settings these tokens were drawn with.
    pub adjust: Adjust,
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// A server colour (`#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, as the
/// current client accepts for role pills); `None` for anything else.
pub fn parse_hex(s: &str) -> Option<Hsla> {
    let h = s.strip_prefix('#')?;
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let wide: String = match h.len() {
        3 | 4 => h.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => h.to_owned(),
        _ => return None,
    };
    let v = u32::from_str_radix(&wide, 16).ok()?;
    Some(if wide.len() == 6 { c(v) } else { ca(v) })
}

fn ca(hex_rgba: u32) -> Hsla {
    let v: Rgba = rgba(hex_rgba);
    v.into()
}

impl ThemeTokens {
    /// The Gunmetal theme: blue-grey surfaces with an ember orange accent.
    pub fn gunmetal() -> Self {
        Self::with_colors("gunmetal", palettes::gunmetal())
    }

    /// The Dark theme: the `tokens.css` defaults (Discord-like greys, blurple
    /// accent).
    pub fn dark() -> Self {
        Self::with_colors("dark", palettes::dark())
    }

    /// The Neon Glow theme: near-black surfaces with the OwnCord cyan accent.
    pub fn neon_glow() -> Self {
        Self::with_colors("neon-glow", palettes::neon_glow())
    }

    /// The Midnight theme: navy surfaces on the dark theme's blurple accent.
    pub fn midnight() -> Self {
        Self::with_colors("midnight", palettes::midnight())
    }

    /// The Light theme: white surfaces, dark text, a darker blurple accent.
    pub fn light() -> Self {
        Self::with_colors("light", palettes::light())
    }

    /// The built-in theme stored under `name` (`dark`, `neon-glow`,
    /// `midnight`, `gunmetal`, `light`); `None` for anything else, including
    /// `system`, which is not a palette (see [`Self::for_setting`]).
    pub fn by_name(name: &str) -> Option<Self> {
        match name {
            "dark" => Some(Self::dark()),
            "neon-glow" => Some(Self::neon_glow()),
            "midnight" => Some(Self::midnight()),
            "gunmetal" => Some(Self::gunmetal()),
            "light" => Some(Self::light()),
            _ => None,
        }
    }

    /// The tokens for a stored theme setting. `system` follows the OS colour
    /// scheme, `dark` when `os_dark` and `light` otherwise (the client's
    /// `SYSTEM_DARK_THEME` and `SYSTEM_LIGHT_THEME`); a known name selects
    /// that theme; anything else falls back to Gunmetal, the default of new
    /// installs.
    pub fn for_setting(value: &str, os_dark: bool) -> Self {
        if value == "system" {
            return if os_dark { Self::dark() } else { Self::light() };
        }
        Self::by_name(value).unwrap_or_else(Self::gunmetal)
    }

    /// `colors` with the spacing, radii, type scale and layout every theme
    /// shares (`tokens.css` `:root`).
    fn with_colors(name: &'static str, colors: Colors) -> Self {
        Self {
            name,
            own_accent: colors.accent,
            colors,
            space: Spacing {
                s1: px(4.),
                s2: px(8.),
                s3: px(12.),
                s4: px(16.),
                s5: px(20.),
                s6: px(24.),
                s8: px(32.),
            },
            radius: Radii {
                panel: px(3.),
                sm: px(4.),
                md: px(8.),
                lg: px(12.),
                pill: px(999.),
            },
            text: FontSizes {
                xxs: px(10.),
                xs: px(12.),
                sm: px(13.),
                md: px(14.),
                lg: px(16.),
                xl: px(20.),
                xxl: px(24.),
                display: px(28.),
            },
            layout: Layout {
                top_bar_height: px(36.),
                tab_row_height: px(32.),
                frame_gap: px(6.),
                sidebar_width: px(260.),
                member_list_width: px(240.),
                header_height: px(48.),
                bottom_bar_height: px(46.),
                avatar_size: px(40.),
                message_content_left: px(72.),
                message_content_right: px(48.),
                message_group_spacing: px(17.),
                form_width: px(400.),
            },
            adjust: Adjust::default(),
        }
    }
}

/// Letter-avatar backgrounds, each dark enough for white initials at
/// 4.5:1 (`AVATAR_COLORS` in `Client/src/features/profiles/avatar.ts`).
pub const AVATAR_COLORS: [u32; 10] = [
    0x5865f2, 0x2e6db4, 0x00796b, 0x2f7d32, 0x8a6d00, 0xa35200, 0xc62828, 0xad1457, 0x7b3fb3,
    0x5c6b7a,
];

/// What a folder of server tabs can be coloured: blue, green, yellow, red,
/// pink and grey (`FOLDER_COLORS` in `Client/src/lib/prefs/serverRailLayout.ts`).
pub const FOLDER_COLORS: [u32; 6] = [0x5865f2, 0x3ba55d, 0xfaa61a, 0xed4245, 0xeb459e, 0x747f8d];

/// The folder colour at `at` in [`FOLDER_COLORS`].
pub fn folder_color(at: u8) -> Hsla {
    c(FOLDER_COLORS
        .get(usize::from(at))
        .copied()
        .unwrap_or(FOLDER_COLORS[0]))
}

/// The tiles of the public server list, which has no pictures (`ICON_COLORS`
/// in `Client/src/features/connection/serverIcon.ts`).
const LISTED_COLORS: [u32; 8] = [
    0x5865f2, 0x57f287, 0xfee75c, 0xeb459e, 0xed4245, 0x3ba55d, 0xfaa61a, 0x5865f2,
];

/// The tile colour of the listed server `name`, the same one in both clients.
pub fn listed_color(name: &str) -> Hsla {
    let hash = name.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    });
    let len = u32::try_from(LISTED_COLORS.len()).unwrap_or(1);
    let i = usize::try_from(hash.unsigned_abs() % len).unwrap_or(0);
    c(LISTED_COLORS.get(i).copied().unwrap_or(LISTED_COLORS[0]))
}

/// The avatar colour of `name`: FNV-1a over UTF-16 code units with a final
/// avalanche, as `pickAvatarColor` does, so both clients agree.
pub fn avatar_color(name: &str) -> Hsla {
    let mut hash: u32 = 0x811c_9dc5;
    for unit in name.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x85eb_ca6b);
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(0xc2b2_ae35);
    hash ^= hash >> 16;
    let len = u32::try_from(AVATAR_COLORS.len()).unwrap_or(1);
    let i = usize::try_from(hash % len).unwrap_or(0);
    c(AVATAR_COLORS.get(i).copied().unwrap_or(0x5865f2))
}

/// The first letter of `name`, upper-cased; `?` when empty
/// (`avatarInitial` in `Client/src/lib/ui/avatar.ts`).
pub fn avatar_initial(name: &str) -> String {
    match name.chars().next() {
        Some(ch) => ch.to_uppercase().collect(),
        None => "?".to_owned(),
    }
}

/// The active theme, as a GPUI global. `epoch` bumps on every change so
/// cached rows re-render (section 10.4).
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    /// The tokens.
    pub tokens: ThemeTokens,
    /// Changes on every theme, density or font-scale change.
    pub epoch: u64,
}

impl Global for Theme {}

impl Theme {
    /// The active tokens.
    pub fn of(cx: &App) -> &ThemeTokens {
        &cx.global::<Self>().tokens
    }

    /// Installs `tokens` and maps them onto the widget kit's theme once.
    pub fn install(tokens: ThemeTokens, cx: &mut App) {
        let epoch = cx.try_global::<Self>().map_or(0, |t| t.epoch + 1);
        cx.set_global(adjust::NameColors::default());
        cx.set_global(Self { tokens, epoch });
        crate::kit::apply_theme(&tokens, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_colours_match_the_current_client() {
        // `AVATAR_COLOR_SAMPLES` in the current client's
        // tests/helpers/avatarColorSamples.ts.
        let samples = [
            ("", 0x2f7d32),
            ("a", 0xa35200),
            ("alice", 0x7b3fb3),
            ("Alice", 0x2e6db4),
            ("bob", 0x5865f2),
            ("carol", 0x5c6b7a),
            ("testuser", 0xc62828),
            ("otheruser", 0x00796b),
            ("user1", 0x5c6b7a),
            ("user2", 0x2e6db4),
            ("Zoë", 0x00796b),
            ("名前", 0x5c6b7a),
        ];
        for (name, hex) in samples {
            assert_eq!(avatar_color(name), c(hex), "{name:?}");
        }
        // What `listedServerIcon` of its serverIcon.ts gives.
        let listed = [
            ("Game Night", 0xFE_E7_5C),
            ("Studio Corner", 0x58_65_F2),
            ("Night Shift Coders", 0xED_42_45),
            ("Boekenclub", 0xFE_E7_5C),
        ];
        for (name, hex) in listed {
            assert_eq!(listed_color(name), c(hex), "{name:?}");
        }
        assert_eq!(avatar_initial("mira"), "M");
        assert_eq!(avatar_initial(""), "?");
    }

    const NAMES: [&str; 5] = ["dark", "neon-glow", "midnight", "gunmetal", "light"];

    fn rgb8(h: Hsla) -> [f64; 3] {
        let r: Rgba = h.into();
        [r.r.into(), r.g.into(), r.b.into()]
    }

    fn luminance(h: Hsla) -> f64 {
        let [r, g, b] = rgb8(h).map(|v| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast(a: Hsla, b: Hsla) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn every_name_round_trips_through_by_name() {
        for name in NAMES {
            let t = ThemeTokens::by_name(name).expect(name);
            assert_eq!(t.name, name);
        }
        assert!(ThemeTokens::by_name("system").is_none());
        assert!(ThemeTokens::by_name("Dark").is_none());
        assert!(ThemeTokens::by_name("").is_none());
    }

    #[test]
    fn themes_share_everything_but_colours() {
        let g = ThemeTokens::gunmetal();
        for name in NAMES {
            let t = ThemeTokens::by_name(name).unwrap();
            assert_eq!(
                (t.space, t.radius, t.text, t.layout),
                (g.space, g.radius, g.text, g.layout)
            );
        }
    }

    #[test]
    fn spot_colours_match_the_current_client() {
        let d = ThemeTokens::dark().colors;
        assert_eq!(d.bg_primary, c(0x313338));
        assert_eq!(d.accent, c(0x5865f2));
        assert_eq!(d.accent_text, c(0xa3aaf8));

        let n = ThemeTokens::neon_glow().colors;
        assert_eq!(n.bg_primary, c(0x17181b));
        assert_eq!(n.accent, c(0x00c8ff));
        assert_eq!(n.accent_hover, c(0x26d0ff));
        assert_eq!(n.on_accent, c(0x000000));
        assert_eq!(n.text_link, c(0x2fd0ff));
        assert_eq!(n.border, ca(0x00c8_ff14));
        // Inherited from tokens.css.
        assert_eq!(n.text_faint, c(0x80848e));

        let m = ThemeTokens::midnight().colors;
        assert_eq!(m.bg_secondary, c(0x16213e));
        assert_eq!(m.bg_input, c(0x232845));
        assert_eq!(m.text_link, c(0x5cc8ff));
        assert_eq!(m.accent, c(0x5865f2));
        assert_eq!(m.bg_hover, c(0x35373c));

        let g = ThemeTokens::gunmetal().colors;
        assert_eq!(g.accent, c(0xff7a45));
        assert_eq!(g.text_muted, c(0x96a2b1));

        let l = ThemeTokens::light().colors;
        assert_eq!(l.bg_primary, c(0xffffff));
        assert_eq!(l.text_normal, c(0x2a2c31));
        assert_eq!(l.accent, c(0x4f5bd5));
        assert_eq!(l.on_accent, c(0xffffff));
        assert_eq!(l.focus_ring, c(0x4752c4));
        assert_eq!(l.danger_fill, c(0xc62828));
        assert_eq!(l.modifier_selected, ca(0x0000_001a));
    }

    #[test]
    fn for_setting_resolves_system_names_and_unknown_values() {
        assert_eq!(ThemeTokens::for_setting("system", true).name, "dark");
        assert_eq!(ThemeTokens::for_setting("system", false).name, "light");
        for name in NAMES {
            assert_eq!(ThemeTokens::for_setting(name, true).name, name);
            assert_eq!(ThemeTokens::for_setting(name, false).name, name);
        }
        assert_eq!(ThemeTokens::for_setting("purple", false).name, "gunmetal");
        assert_eq!(ThemeTokens::for_setting("", true).name, "gunmetal");
    }

    #[test]
    fn body_text_reads_on_every_surface_of_every_theme() {
        for name in NAMES {
            let k = ThemeTokens::by_name(name).unwrap().colors;
            for (what, bg) in [
                ("bg_primary", k.bg_primary),
                ("bg_secondary", k.bg_secondary),
            ] {
                let r = contrast(k.text_normal, bg);
                assert!(r >= 4.5, "{name}: text_normal on {what} is {r:.2}:1");
            }
        }
    }

    #[test]
    fn a_scroll_bar_shows_on_every_surface_of_every_theme() {
        for name in NAMES {
            let k = ThemeTokens::by_name(name).unwrap().colors;
            for bg in [k.bg_primary, k.bg_secondary, k.bg_tertiary] {
                let r = contrast(k.scrollbar_thumb, bg);
                assert!(r >= 3., "{name}: {r:.2}:1");
            }
        }
    }

    /// Green, yellow and red words and signs, those in the accent, and the
    /// quieter ones.
    #[test]
    fn coloured_words_read_on_every_surface_of_every_theme() {
        for name in NAMES {
            let k = ThemeTokens::by_name(name).unwrap().colors;
            for (what, text) in [
                ("text_positive", k.text_positive),
                ("text_warning", k.text_warning),
                ("text_danger", k.text_danger),
                ("accent_text", k.accent_text),
                ("text_muted", k.text_muted),
                ("text_faint", k.text_faint),
            ] {
                for bg in [k.bg_primary, k.bg_secondary, k.bg_tertiary] {
                    let r = contrast(text, bg);
                    assert!(r >= 4.5, "{name}: {what} is {r:.2}:1");
                }
            }
            let pointed_at = k.bg_secondary.blend(k.modifier_hover);
            let r = contrast(k.text_danger, pointed_at);
            assert!(r >= 4.5, "{name}: a red menu entry is {r:.2}:1");
        }
    }
}
