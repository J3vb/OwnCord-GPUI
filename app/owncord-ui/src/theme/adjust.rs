//! What the user's appearance and accessibility settings change about a
//! theme (D-220): text size, high contrast, link underlines, role colours
//! and saturation.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/prefs/appearance.ts` (`effectiveFontSize`),
//! `Client/src/styles/app/accessibility.css` (the high contrast overrides
//! and what saturation touches) and `readableRoleColor` in
//! `Client/src/lib/prefs/themes.ts`.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::{App, Global, Hsla};

use super::contrast::{clamp_text, from_rgb8, mix, reads, rgb8, saturate};
use super::{Theme, ThemeTokens, c, ca};

/// The text size the type scale is written for.
pub const BASE_TEXT_PX: i64 = 16;
/// The smallest text size Large font leaves.
pub const LARGE_TEXT_PX: i64 = 18;
/// Tint of a row that mentions the reader, one point over what is drawn so
/// that rounding never takes a name under the limit.
const MENTION_TINT: f64 = 0.13;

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
}

impl Default for Adjust {
    fn default() -> Self {
        Self {
            text_px: BASE_TEXT_PX,
            high_contrast: false,
            underline_links: false,
            role_colors: true,
            saturation: 100,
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
        if adjust.high_contrast {
            self.raise_contrast();
        }
        self.adjust = adjust;
        self
    }

    fn raise_contrast(&mut self) {
        let k = &mut self.colors;
        if self.name == "light" {
            k.text_normal = c(0x000000);
            k.text_muted = c(0x2e3035);
            k.bg_active = ca(0x0000_0026);
            k.accent_text = c(0x4150c4);
            k.focus_ring = c(0x4752c4);
            return;
        }
        k.text_normal = c(0xffffff);
        k.text_muted = c(0xcccccc);
        k.bg_active = ca(0xffff_ff26);
        let strong = c(match self.name {
            "neon-glow" => 0x2fd0ff,
            "gunmetal" => 0xff7a45,
            _ => 0xa3aaf8,
        });
        k.accent_text = strong;
        k.focus_ring = strong;
    }

    /// `color` at the chosen saturation.
    #[must_use]
    pub(crate) fn vivid(&self, color: Hsla) -> Hsla {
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
    use super::super::contrast::{TEXT_MIN, ratio};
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
        assert_eq!((big.space, big.layout), (base.space, base.layout));
        // Large font raises, never lowers.
        assert_eq!(Adjust::text_size(14, true), 18);
        assert_eq!(Adjust::text_size(20, true), 20);
        assert_eq!(Adjust::text_size(14, false), 14);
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
