//! What the user's appearance and accessibility settings change about a
//! theme (D-220): text size, accent colour, message density, high contrast,
//! link underlines, role colours and saturation.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/prefs/appearance.ts` (`effectiveFontSize`),
//! `Client/src/styles/app/accessibility.css` (the high contrast overrides
//! and what saturation touches), `readableRoleColor` and `applyAccent` in
//! `Client/src/lib/prefs/themes.ts` and `deriveAccentTokens` in
//! `Client/src/lib/text/colorContrast.ts`.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{App, Global, Hsla, Pixels};

use super::contrast::{TEXT_MIN, clamp_text, from_rgb8, mix, ratio, reads, rgb8, saturate};
use super::{FontSizes, OWN_THEME, Theme, ThemeTokens, c, ca};

/// The text size the type scale is written for.
pub const BASE_TEXT_PX: i64 = 16;
/// The smallest text size Large font leaves.
pub const LARGE_TEXT_PX: i64 = 18;
/// Tint of a row that mentions the reader, one point over what is drawn so
/// that rounding never takes a name under the limit.
pub(super) const MENTION_TINT: f64 = 0.13;

/// Contrast a focus ring needs on every surface it is drawn on.
const RING_MIN: f64 = 3.;

/// How message rows are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    /// Avatar, name and time over the text. A theme has it until the
    /// settings say which, whose own default is Log.
    #[default]
    Cosy,
    /// Small avatars, smaller text and tighter rows.
    Compact,
    /// Time, avatar, name and text on one line, in the main chat.
    Log,
}

/// The settings that change how a theme is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Adjust {
    /// The size of normal message text, px.
    pub text_px: i64,
    /// Stronger text colours.
    pub high_contrast: bool,
    /// Links in messages are always underlined.
    pub underline_links: bool,
    /// Names are drawn in their role's colour.
    pub role_colors: bool,
    /// How vivid names and primary buttons are, percent.
    pub saturation: i64,
    /// The user's accent colour (`0xrrggbb`); `None` keeps the theme's.
    pub accent: Option<u32>,
    /// How message rows are laid out.
    pub density: Density,
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            text_px: BASE_TEXT_PX,
            high_contrast: false,
            underline_links: false,
            role_colors: true,
            saturation: 100,
            accent: None,
            density: Density::Cosy,
        }
    }
}

impl Adjust {
    /// The text size to draw: `chosen`, raised (never lowered) by Large
    /// font.
    #[must_use]
    pub fn text_size(chosen: i64, large: bool) -> i64 {
        if large {
            chosen.max(LARGE_TEXT_PX)
        } else {
            chosen
        }
    }
}

/// A fill in its three states and the text that reads on all of them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fill {
    pub rest: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub text: Hsla,
}

impl Fill {
    /// Black or white text, whichever reads better on `rest`. Hover and
    /// pressed move away from the text, so it only ever reads better there.
    pub(super) fn of(rest: Hsla) -> Self {
        let fill = rgb8(rest);
        let (white, black) = ([255.; 3], [0.; 3]);
        let (text, away) = if ratio(fill, white) >= ratio(fill, black) {
            (white, black)
        } else {
            (black, white)
        };
        Self {
            rest,
            hover: from_rgb8(mix(fill, away, 0.15)),
            active: from_rgb8(mix(fill, away, 0.3)),
            text: from_rgb8(text),
        }
    }
}

impl FontSizes {
    /// A size between two steps of the scale: `size` px at the default text
    /// size. It follows the setting as the steps do.
    #[must_use]
    pub fn between(&self, size: f32) -> Pixels {
        #[expect(clippy::cast_precision_loss, reason = "a small number")]
        let base = BASE_TEXT_PX as f32;
        self.lg * (size / base)
    }
}

impl ThemeTokens {
    /// The theme as the settings in `adjust` draw it.
    #[must_use]
    pub fn adjusted(mut self, adjust: Adjust) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "two small numbers")]
        let scale = adjust.text_px as f32 / BASE_TEXT_PX as f32;
        let t = &mut self.text;
        for size in [
            &mut t.xxs,
            &mut t.xs,
            &mut t.sm,
            &mut t.md,
            &mut t.lg,
            &mut t.xl,
            &mut t.xxl,
            &mut t.display,
        ] {
            *size *= scale;
        }
        // The user picked the accent of their own theme with the theme.
        if let Some(accent) = adjust.accent.filter(|_| self.name != OWN_THEME) {
            self.set_accent(accent);
        }
        if adjust.high_contrast {
            self.raise_contrast();
        }
        self.adjust = adjust;
        self
    }

    /// Fills take the user's colour, and the colours on and around them are
    /// worked out from it. As text or a focus ring it is used only where it
    /// reads on every surface; elsewhere the theme's own colour stays.
    fn set_accent(&mut self, hex: u32) {
        let k = &mut self.colors;
        let accent = rgb8(c(hex));
        let fill = Fill::of(c(hex));
        k.accent = fill.rest;
        k.on_accent = fill.text;
        k.accent_hover = fill.hover;
        k.accent_active = fill.active;
        let worst = [k.bg_primary, k.bg_secondary, k.bg_tertiary, k.bg_input]
            .map(|s| ratio(accent, rgb8(s)))
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        if worst >= TEXT_MIN {
            k.accent_text = c(hex);
        }
        if worst >= RING_MIN {
            k.focus_ring = c(hex);
        }
    }

    fn raise_contrast(&mut self) {
        let k = &mut self.colors;
        let light = k.is_light();
        let muted = if light {
            k.text_normal = c(0x000000);
            k.bg_active = ca(0x0000_0026);
            c(0x2e3035)
        } else {
            k.text_normal = c(0xffffff);
            k.bg_active = ca(0xffff_ff26);
            c(0xcccccc)
        };
        // The quiet text of an own theme may be clearer already.
        let on_chat = |ink: Hsla| ratio(rgb8(ink), rgb8(k.bg_primary));
        if on_chat(muted) > on_chat(k.text_muted) {
            k.text_muted = muted;
        }
        // A step below, so that a muted channel still differs.
        k.text_faint = k.quieter();
        k.text_micro = k.text_faint;
        k.scrollbar_thumb = k.text_muted;
        if self.name == OWN_THEME {
            let strong = k.accent_as_text().unwrap_or(k.text_normal);
            k.accent_text = strong;
            k.focus_ring = strong;
            return;
        }
        if light {
            k.accent_text = c(0x4150c4);
            k.focus_ring = c(0x4752c4);
            return;
        }
        let strong = c(match self.name {
            "neon-glow" => 0x2fd0ff,
            "gunmetal" => 0xff7a45,
            _ => 0xa3aaf8,
        });
        k.accent_text = strong;
        k.focus_ring = strong;
    }

    /// The primary button's colours at the chosen saturation. A paler accent
    /// can be lighter or darker than the accent itself, so its text and its
    /// other states are worked out again.
    #[must_use]
    pub(crate) fn button(&self) -> Fill {
        let k = &self.colors;
        if self.adjust.saturation >= 100 {
            return Fill {
                rest: k.accent,
                hover: k.accent_hover,
                active: k.accent_active,
                text: k.on_accent,
            };
        }
        Fill::of(self.vivid(k.accent))
    }

    /// `color` at the chosen saturation.
    #[must_use]
    fn vivid(&self, color: Hsla) -> Hsla {
        if self.adjust.saturation >= 100 {
            return color;
        }
        #[expect(clippy::cast_precision_loss, reason = "0 to 100")]
        let amount = self.adjust.saturation as f64 / 100.;
        saturate(color, amount)
    }

    /// The role colour `raw` as a name's text colour: readable on the
    /// message list and the side columns, else the normal text colour.
    fn readable_name(&self, raw: Hsla) -> Hsla {
        let k = &self.colors;
        // Less saturation changes how light a colour is, so it comes first and
        // the check sees the colour that is drawn.
        let raw = rgb8(self.vivid(raw));
        let main = rgb8(k.bg_primary);
        let side = rgb8(k.bg_secondary);
        let text = if self.adjust.high_contrast {
            // The exact colour on every surface, or none.
            let all = [main, side, rgb8(k.bg_tertiary), rgb8(k.bg_input)];
            reads(raw, &all).then_some(raw)
        } else {
            clamp_text(raw, &[main, side, mix(main, rgb8(k.yellow), MENTION_TINT)])
        };
        text.map_or(k.text_normal, from_rgb8)
    }
}

/// Name colours worked out for the active theme, by requested colour.
/// Emptied whenever the theme changes.
#[derive(Default)]
pub(super) struct NameColors(RefCell<HashMap<[u8; 3], Hsla>>);

impl Global for NameColors {}

/// Most colours remembered; a server has far fewer roles.
const MAX_NAME_COLORS: usize = 1024;

impl Theme {
    /// The colour a name with the role colour `raw` is drawn in; `None`
    /// (the caller's default) without one, or with role colours off.
    pub fn name_color(raw: Option<Hsla>, cx: &App) -> Option<Hsla> {
        let t = Self::of(cx);
        let raw = raw.filter(|_| t.adjust.role_colors)?;
        let Some(known) = cx.try_global::<NameColors>() else {
            return Some(t.readable_name(raw));
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "rounded 0 to 255"
        )]
        let key = rgb8(raw).map(|v| v as u8);
        if let Some(color) = known.0.borrow().get(&key) {
            return Some(*color);
        }
        let color = t.readable_name(raw);
        let mut map = known.0.borrow_mut();
        if map.len() >= MAX_NAME_COLORS {
            map.clear();
        }
        map.insert(key, color);
        Some(color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    const NAMES: [&str; 5] = ["dark", "neon-glow", "midnight", "gunmetal", "light"];

    #[test]
    fn text_scales_as_the_current_client_and_layout_stays() {
        let base = ThemeTokens::gunmetal();
        assert_eq!(base.adjusted(Adjust::default()), base);
        let big = base.adjusted(Adjust {
            text_px: 20,
            ..Adjust::default()
        });
        assert_eq!(big.text.lg, px(20.));
        assert_eq!(big.text.xs, px(15.));
        assert_eq!(base.text.between(18.), px(18.));
        assert_eq!(big.text.between(18.), px(22.5));
        assert_eq!((big.space, big.layout), (base.space, base.layout));
        // Large font raises, never lowers.
        assert_eq!(Adjust::text_size(14, true), 18);
        assert_eq!(Adjust::text_size(20, true), 20);
        assert_eq!(Adjust::text_size(14, false), 14);
    }

    #[test]
    fn an_accent_brings_its_own_colours_and_reads_where_it_is_text() {
        let with = |name: &str, accent: u32| {
            ThemeTokens::by_name(name).unwrap().adjusted(Adjust {
                accent: Some(accent),
                ..Adjust::default()
            })
        };
        // The current client's test vectors (color-contrast.test.ts).
        let k = with("gunmetal", 0xff7a45).colors;
        let hex = |h: Hsla| rgb8(h);
        assert_eq!(hex(k.on_accent), hex(c(0x000000)));
        assert_eq!(hex(k.accent_hover), hex(c(0xff8e61)));
        assert_eq!(hex(k.accent_active), hex(c(0xffa27d)));
        assert_eq!(hex(k.accent_text), hex(c(0xff7a45)));
        let dark = ThemeTokens::dark().colors;
        let blurple = with("dark", 0x5865f2).colors;
        assert_eq!(hex(blurple.on_accent), hex(c(0xffffff)));
        assert_eq!(hex(blurple.accent_hover), [75., 86., 206.]);
        assert_eq!(blurple.accent_text, dark.accent_text, "2.7:1: not as text");
        assert_eq!(blurple.focus_ring, dark.focus_ring);
        let green = with("dark", 0x3ba55d).colors;
        assert_eq!(green.accent_text, dark.accent_text);
        assert_eq!(hex(green.focus_ring), hex(c(0x3ba55d)), "a ring, not text");
        // Text on the fill reads for any colour, at rest, hovered and pressed.
        for i in 0..4096_u32 {
            let raw = ((i >> 8) * 17) << 16 | (((i >> 4) & 15) * 17) << 8 | ((i & 15) * 17);
            let k = with("dark", raw).colors;
            for fill in [k.accent, k.accent_hover, k.accent_active] {
                assert!(ratio(hex(k.on_accent), hex(fill)) >= TEXT_MIN, "{raw:06x}");
            }
        }
    }

    #[test]
    fn high_contrast_text_reads_better_in_every_theme() {
        for name in NAMES {
            let plain = ThemeTokens::by_name(name).unwrap();
            let high = plain.adjusted(Adjust {
                high_contrast: true,
                ..Adjust::default()
            });
            let on = |k: &super::super::Colors, fg: Hsla| ratio(rgb8(fg), rgb8(k.bg_primary));
            let (p, h) = (&plain.colors, &high.colors);
            assert!(
                on(h, h.text_normal) >= on(p, p.text_normal),
                "{name} normal"
            );
            assert!(on(h, h.text_muted) > on(p, p.text_muted), "{name} muted");
            assert!(on(h, h.accent_text) >= TEXT_MIN, "{name} accent text");
        }
    }

    #[test]
    fn role_colours_read_in_every_theme() {
        for name in NAMES {
            let t = ThemeTokens::by_name(name).unwrap();
            for raw in [0xff0000, 0x206694, 0x5865f2, 0x000000, 0xffffff] {
                let out = rgb8(t.readable_name(c(raw)));
                assert!(
                    reads(
                        out,
                        &[rgb8(t.colors.bg_primary), rgb8(t.colors.bg_secondary)]
                    ),
                    "{name}: {raw:06x}"
                );
            }
        }
        // High contrast shows the exact colour or none.
        let t = ThemeTokens::dark().adjusted(Adjust {
            high_contrast: true,
            ..Adjust::default()
        });
        assert_eq!(t.readable_name(c(0x206694)), t.colors.text_normal);
        assert_eq!(rgb8(t.readable_name(c(0x57f287))), rgb8(c(0x57f287)));
    }

    #[test]
    fn less_vivid_names_still_read_with_high_contrast() {
        for name in NAMES {
            let t = |saturation| {
                ThemeTokens::by_name(name).unwrap().adjusted(Adjust {
                    high_contrast: true,
                    saturation,
                    ..Adjust::default()
                })
            };
            // 0x00bbf6 reads on the dark theme, but its grey does not.
            for raw in [0x00bbf6, 0x57f287, 0xff0000] {
                for saturation in [0, 50, 100] {
                    let t = t(saturation);
                    let k = &t.colors;
                    let all = [k.bg_primary, k.bg_secondary, k.bg_tertiary, k.bg_input].map(rgb8);
                    assert!(
                        reads(rgb8(t.readable_name(c(raw))), &all),
                        "{name}: {raw:06x} at {saturation}"
                    );
                }
            }
        }
    }

    /// Pure red takes black text, but its grey is dark: white reads there.
    #[test]
    fn button_text_reads_at_any_saturation() {
        for name in NAMES {
            for saturation in [0, 30, 60, 99, 100] {
                for accent in [None, Some(0xff0000), Some(0x0000ff), Some(0x00ff00)] {
                    let t = ThemeTokens::by_name(name).unwrap().adjusted(Adjust {
                        accent,
                        saturation,
                        ..Adjust::default()
                    });
                    let b = t.button();
                    if accent.is_none() && saturation == 100 {
                        // The palette's own colours, as drawn.
                        assert_eq!(b.text, t.colors.on_accent);
                        continue;
                    }
                    for fill in [b.rest, b.hover, b.active] {
                        assert!(
                            ratio(rgb8(b.text), rgb8(fill)) >= TEXT_MIN,
                            "{name}: {accent:?} at {saturation}"
                        );
                    }
                }
            }
        }
    }

    /// The kit draws our secondary button from its `button` colours (G-582).
    #[gpui::test]
    fn the_kits_buttons_use_our_colours(cx: &mut gpui::TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            for name in NAMES {
                let t = ThemeTokens::by_name(name).unwrap();
                Theme::install(t, cx);
                let k = gpui_kit::component::Theme::global(cx);
                assert_eq!(k.button, t.colors.bg_input, "{name}");
                assert_eq!(k.button_foreground, t.colors.text_normal, "{name}");
            }
        });
    }

    /// A mention of the reader in Light, role mentions and the bar over a
    /// spoiler stand out from the message.
    #[gpui::test]
    fn what_is_marked_in_a_message_can_be_seen(cx: &mut gpui::TestAppContext) {
        use crate::rich_text::{Chip, chip_colors, spoiler_bar};
        crate::testing::init(cx);
        cx.update(|cx| {
            for name in NAMES {
                Theme::install(ThemeTokens::by_name(name).unwrap(), cx);
                let k = Theme::of(cx).colors;
                let chat = rgb8(k.bg_primary);
                let over = |ground: [f64; 3], color: Hsla| mix(ground, rgb8(color), color.a.into());
                let bar = |on| ratio(over(chat, spoiler_bar(on, &k)), chat);
                assert!(bar(false) > 1.5 && bar(true) > bar(false) + 0.5, "{name}");
                for raw in [0x992d22, 0xf1c40f, 0x2ecc71] {
                    let color = Some(c(raw));
                    let role = Chip::Role { me: false, color };
                    let (ink, ground) = chip_colors(role, k.text_normal, cx);
                    let on = over(chat, ground.unwrap());
                    assert!(ratio(rgb8(ink), on) > 4.2, "{name} {raw:06x}");
                }
                if name == "light" {
                    let me = Chip::Mention { me: true };
                    let (ink, ground) = chip_colors(me, k.text_normal, cx);
                    let row = mix(chat, rgb8(k.yellow), MENTION_TINT);
                    let on = over(row, ground.unwrap());
                    assert!(ratio(rgb8(ink), on) >= TEXT_MIN);
                }
            }
        });
    }

    #[gpui::test]
    fn name_colours_follow_the_switch_and_the_theme(cx: &mut gpui::TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            let red = Some(c(0xff0000));
            assert_eq!(Theme::name_color(None, cx), None);
            let dark = Theme::name_color(red, cx).unwrap();
            assert_eq!(Theme::name_color(red, cx), Some(dark), "remembered");
            Theme::install(ThemeTokens::light(), cx);
            let light = Theme::name_color(red, cx).unwrap();
            assert_ne!(dark, light, "worked out again for the new theme");
            Theme::install(
                ThemeTokens::light().adjusted(Adjust {
                    role_colors: false,
                    ..Adjust::default()
                }),
                cx,
            );
            assert_eq!(Theme::name_color(red, cx), None);
        });
    }
}
