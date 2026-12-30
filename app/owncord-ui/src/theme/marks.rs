//! Colours that are worked out from those of the theme, so that they do in
//! every theme and with every accent: what selected text stands on, the box
//! of a mention, and the colours of dots and lines.

use gpui::Hsla;

use super::Colors;
use super::adjust::MENTION_TINT;
use super::contrast::{clamp_text, from_rgb8, mix, ratio, reads, rgb8};

/// How much of the accent selected text stands on, the most first.
const SELECTED: [f32; 4] = [0.35, 0.3, 0.25, 0.2];
/// How much a selection differs from what is around it, at least.
const SELECTED_MIN: f64 = 1.3;
/// The faintest box of a mention, which still shows on the row of one, and
/// the steps to it.
const BOX_LEAST: f32 = 0.18;
const BOX_STEP: f32 = 0.02;
/// Contrast of a dot or a line that says something by itself.
const SIGN_MIN: f64 = 3.;

impl Colors {
    /// What selected text stands on, in a message and in a field: the accent,
    /// or its colour for words where the accent is as light as the theme.
    pub(crate) fn selection(&self) -> Hsla {
        let grounds = [self.bg_primary, self.bg_secondary, self.bg_input].map(rgb8);
        let over = |color: Hsla, part: f32| grounds.map(|g| mix(g, rgb8(color), part.into()));
        let seen = |color: Hsla| {
            let mut pairs = grounds.into_iter().zip(over(color, SELECTED[0]));
            pairs.all(|(ground, selected)| ratio(ground, selected) >= SELECTED_MIN)
        };
        let color = if seen(self.accent) {
            self.accent
        } else {
            self.accent_text
        };
        let text = rgb8(self.text_normal);
        let part = SELECTED.into_iter().find(|p| reads(text, &over(color, *p)));
        color.opacity(part.unwrap_or(SELECTED[3]))
    }

    /// The words and the box of a mention in a message: words in `ink` on as
    /// much of `tint`, `most` at the most, as they can be read on; where that
    /// is not enough the words are lighter or darker than `ink`. The row of a
    /// message that mentions the reader has a tint of its own.
    pub(crate) fn chip(&self, ink: Hsla, tint: Hsla, most: f32) -> (Hsla, Hsla) {
        let chat = rgb8(self.bg_primary);
        let rows = [chat, mix(chat, rgb8(self.yellow), MENTION_TINT)];
        let boxed = |part: f32| rows.map(|row| mix(row, rgb8(tint), part.into()));
        let mut part = most;
        while part > BOX_LEAST && !reads(rgb8(ink), &boxed(part)) {
            part = (part - BOX_STEP).max(BOX_LEAST);
        }
        let grounds = boxed(part);
        let ink = if reads(rgb8(ink), &grounds) {
            ink
        } else {
            clamp_text(rgb8(ink), &grounds).map_or(self.text_normal, from_rgb8)
        };
        (ink, tint.opacity(part))
    }

    /// `fill` as a dot or a line that says something by itself: darker in a
    /// light theme and lighter in a dark one, as far as it takes to stand out
    /// from every surface.
    #[must_use]
    pub fn sign(&self, fill: Hsla) -> Hsla {
        let surfaces = [self.bg_primary, self.bg_secondary, self.bg_tertiary].map(rgb8);
        let shows = |color| surfaces.iter().all(|s| ratio(color, *s) >= SIGN_MIN);
        let from = rgb8(fill);
        if shows(from) {
            return fill;
        }
        let to = if self.is_light() { [0.; 3] } else { [255.; 3] };
        let steps = (1..=20).map(|n| mix(from, to, f64::from(n) * 0.05));
        steps
            .into_iter()
            .find(|c| shows(*c))
            .map_or(fill, from_rgb8)
    }

    /// `fill` as the track of a switch: darker where the white knob would
    /// not show on it.
    #[must_use]
    pub fn under_knob(&self, fill: Hsla) -> Hsla {
        let knob = rgb8(self.on_fill);
        let from = rgb8(fill);
        if ratio(knob, from) >= SIGN_MIN {
            return fill;
        }
        let steps = (1..=20).map(|n| mix(from, [0.; 3], f64::from(n) * 0.05));
        steps
            .into_iter()
            .find(|c| ratio(knob, *c) >= SIGN_MIN)
            .map_or(fill, from_rgb8)
    }

    /// The fill of what joins or accepts, hovered.
    #[must_use]
    pub fn success_fill_hover(&self) -> Hsla {
        Hsla {
            l: self.success_fill.l * 0.9,
            ..self.success_fill
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::contrast::TEXT_MIN;
    use crate::theme::{Adjust, Theme, ThemeTokens, c};

    const NAMES: [&str; 5] = ["dark", "neon-glow", "midnight", "gunmetal", "light"];
    /// The accents the settings offer that are furthest from each other, and
    /// both ends of what a person can type.
    const ACCENTS: [u32; 7] = [
        0x5865f2, 0xfee75c, 0x57f287, 0x00c8ff, 0xe78b38, 0x000000, 0xffffff,
    ];

    /// Every built-in theme, plain and with High contrast, and two made by a
    /// person: paper with ink, and a chat of a middling grey.
    fn themes() -> Vec<(String, ThemeTokens)> {
        let own = |base: &str, set: &[(&str, u32)]| {
            ThemeTokens::own(base, |name| {
                let (_, hex) = set.iter().find(|(n, _)| *n == name)?;
                Some(c(*hex))
            })
        };
        let paper = [
            ("bg-primary", 0xf7f0e3),
            ("bg-secondary", 0xefe5d2),
            ("bg-tertiary", 0xe6d9c0),
            ("bg-input", 0xffffff),
            ("text-normal", 0x3a2f25),
            ("text-muted", 0x54473a),
            ("accent", 0xb4531f),
        ];
        let slate = [
            ("bg-primary", 0x454a55),
            ("bg-secondary", 0x3d424c),
            ("bg-tertiary", 0x343841),
            ("bg-input", 0x4c515d),
            ("text-normal", 0xf4f5f7),
            ("text-muted", 0xd2d6dd),
            ("accent", 0x8fb4ff),
        ];
        let mut out: Vec<(String, ThemeTokens)> = NAMES
            .map(|n| (n.to_owned(), ThemeTokens::by_name(n).unwrap()))
            .into();
        out.push(("paper".into(), own("gunmetal", &paper)));
        out.push(("slate".into(), own("dark", &slate)));
        let high = Adjust {
            high_contrast: true,
            ..Adjust::default()
        };
        let raised = out.clone().into_iter();
        out.extend(raised.map(|(n, t)| (format!("{n}, high contrast"), t.adjusted(high))));
        out
    }

    /// Selected text can be told from the rest and read, with any accent.
    #[test]
    fn a_selection_shows_and_its_text_reads() {
        for (name, t) in themes() {
            let accents = ACCENTS.into_iter().map(Some).chain([None]);
            for accent in accents {
                let k = t.adjusted(Adjust { accent, ..t.adjust }).colors;
                let selection = k.selection();
                for ground in [k.bg_primary, k.bg_secondary, k.bg_input].map(rgb8) {
                    let on = mix(ground, rgb8(selection), selection.a.into());
                    let what = format!("{name}, {accent:06x?}");
                    assert!(ratio(on, ground) >= 1.2, "{what} does not show");
                    assert!(ratio(rgb8(k.text_normal), on) >= TEXT_MIN, "{what}");
                }
            }
        }
    }

    /// A mention of the reader, of their role and of others, on a plain row
    /// and on one that is marked for the reader.
    #[gpui::test]
    fn a_mention_reads_in_every_theme(cx: &mut gpui::TestAppContext) {
        use crate::rich_text::{Chip, chip_colors};
        crate::testing::init(cx);
        cx.update(|cx| {
            for (name, t) in themes() {
                Theme::install(t, cx);
                let k = t.colors;
                let chat = rgb8(k.bg_primary);
                let roles = [None, Some(0x992d22), Some(0xf1c40f), Some(0x2ecc71)];
                let mut chips = vec![Chip::Channel, Chip::Invite];
                for me in [true, false] {
                    chips.push(Chip::Mention { me });
                    chips.extend(roles.map(|r| Chip::Role {
                        me,
                        color: r.map(c),
                    }));
                }
                for chip in chips {
                    let (ink, ground) = chip_colors(chip, k.text_normal, cx);
                    let ground = ground.unwrap();
                    for tint in [0., 0.08, 0.12] {
                        let row = mix(chat, rgb8(k.yellow), tint);
                        let on = mix(row, rgb8(ground), ground.a.into());
                        let found = ratio(rgb8(ink), on);
                        assert!(
                            found >= TEXT_MIN,
                            "{name}: {chip:?} on {tint} is {found:.2}"
                        );
                    }
                }
            }
        });
    }

    /// The quietest words read too, are quieter than muted ones, and High
    /// contrast makes them clearer.
    #[test]
    fn quiet_words_read_in_every_theme() {
        for (name, t) in themes() {
            let k = t.colors;
            let on_chat = |ink: Hsla| ratio(rgb8(ink), rgb8(k.bg_primary));
            let faint = on_chat(k.text_faint);
            assert!(faint >= TEXT_MIN, "{name}: {faint:.2}");
            assert!(faint < on_chat(k.text_muted), "{name}: {faint:.2}");
            let high = Adjust {
                high_contrast: true,
                ..t.adjust
            };
            let raised = ratio(rgb8(t.adjusted(high).colors.text_faint), rgb8(k.bg_primary));
            // The quiet text of the own ones may be as clear already.
            let same = raised == faint && !NAMES.contains(&name.as_str());
            assert!(raised > faint || same, "{name}: {raised:.2}");
        }
    }

    /// The presence dots, the lines of server folders and the fields' edges,
    /// which also fill what is empty, can be told from what is under them.
    #[test]
    fn dots_and_lines_show_in_every_theme() {
        use owncord_client::types::UserStatus::{Dnd, Idle, Invisible, Offline, Online};
        for (name, t) in themes() {
            let k = t.colors;
            let dots = [Online, Idle, Dnd, Offline, Invisible];
            let dots = dots.map(|s| crate::components::status_color(s, &k));
            let folders = (0..6).map(|n| k.sign(crate::theme::folder_color(n)));
            for sign in dots.into_iter().chain(folders).chain([k.border_control]) {
                for ground in [k.bg_primary, k.bg_secondary, k.bg_tertiary] {
                    let r = ratio(rgb8(sign), rgb8(ground));
                    assert!(r >= 2.99, "{name}: {sign:?} is {r:.2}");
                }
            }
        }
        // Where they show already they stay as they are.
        let k = ThemeTokens::dark().colors;
        assert_eq!(k.sign(k.green), k.green);
    }

    /// The knob of a switch on its track, on and off, with any accent.
    #[test]
    fn the_knob_of_a_switch_shows_in_every_theme() {
        for (name, t) in themes() {
            for accent in ACCENTS.into_iter().map(Some).chain([None]) {
                let k = t.adjusted(Adjust { accent, ..t.adjust }).colors;
                for track in [k.under_knob(k.green), k.under_knob(k.text_faint)] {
                    let r = ratio(rgb8(k.on_fill), rgb8(track));
                    assert!(r >= SIGN_MIN, "{name}, {accent:06x?}: {r:.2}");
                }
            }
        }
    }

    /// White on the fill of what joins, and on that of a mention count.
    #[test]
    fn white_reads_on_the_fills_of_buttons_and_counts() {
        for (name, t) in themes() {
            let k = t.colors;
            for fill in [k.success_fill, k.success_fill_hover(), k.danger_fill] {
                let r = ratio(rgb8(k.on_fill), rgb8(fill));
                assert!(r >= TEXT_MIN, "{name}: {r:.2}");
            }
        }
    }

    /// The box stays as strong as it was drawn where the words read on it.
    #[test]
    fn a_box_is_fainter_only_where_it_must() {
        let k = ThemeTokens::light().colors;
        let (ink, ground) = k.chip(k.text_warning, k.yellow, 0.28);
        assert_eq!((ink, ground), (k.text_warning, k.yellow.opacity(0.28)));
        let k = ThemeTokens::dark().colors;
        let (ink, ground) = k.chip(k.text_warning, k.yellow, 0.28);
        assert!(ground.a < 0.28 && ground.a >= BOX_LEAST);
        assert!((ink.h - k.text_warning.h).abs() < 0.01, "still yellow");
    }
}
