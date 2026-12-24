//! A theme made by the user (UI-126): a built-in palette with some colours
//! replaced. The few a person picks (surfaces, text, accent, links) give the
//! rest, so a new chat colour brings its own borders and hover colours; a
//! colour the theme names itself is used as it is.

use gpui::Hsla;

use super::adjust::Fill;
use super::contrast::{TEXT_MIN, clamp_text, from_rgb8, mix, ratio, reads, rgb8};
use super::{Colors, ThemeTokens, palettes};

/// The name of every theme the user made, in [`ThemeTokens::name`].
pub const OWN_THEME: &str = "own";

/// The colours the editor offers. Each other one follows from these.
pub const PICKED: [&str; 8] = [
    "bg-primary",
    "text-normal",
    "bg-secondary",
    "text-muted",
    "bg-tertiary",
    "accent",
    "bg-input",
    "text-link",
];

/// What follows from the accent, not from the surfaces and the text.
const OF_ACCENT: [&str; 5] = [
    "accent-hover",
    "accent-active",
    "on-accent",
    "accent-text",
    "focus-ring",
];

/// Whether the colour `name` is worked out from the picked colour `from`.
#[must_use]
pub fn follows(name: &str, from: &str) -> bool {
    !PICKED.contains(&name)
        && from != "text-link"
        && (from == "accent") == OF_ACCENT.contains(&name)
}

macro_rules! names {
    ($($name:literal => $field:ident),+ $(,)?) => {
        impl Colors {
            /// The names of the colours, as the current client's CSS custom
            /// properties without the leading `--`.
            pub const NAMES: &'static [&'static str] = &[$($name),+];

            /// The colour `name`.
            #[must_use]
            pub fn named(&self, name: &str) -> Option<Hsla> {
                match name {
                    $($name => Some(self.$field),)+
                    _ => None,
                }
            }

            fn named_mut(&mut self, name: &str) -> Option<&mut Hsla> {
                match name {
                    $($name => Some(&mut self.$field),)+
                    _ => None,
                }
            }
        }
    };
}

names! {
    "bg-primary" => bg_primary,
    "bg-secondary" => bg_secondary,
    "bg-tertiary" => bg_tertiary,
    "bg-input" => bg_input,
    "bg-hover" => bg_hover,
    "bg-active" => bg_active,
    "bg-overlay" => bg_overlay,
    "bg-modifier-hover" => modifier_hover,
    "bg-modifier-active" => modifier_active,
    "bg-modifier-selected" => modifier_selected,
    "border" => border,
    "border-strong" => border_strong,
    "border-control" => border_control,
    "text-normal" => text_normal,
    "text-muted" => text_muted,
    "text-faint" => text_faint,
    "text-micro" => text_micro,
    "header-primary" => header_primary,
    "header-secondary" => header_secondary,
    "channel-icon" => channel_icon,
    "text-link" => text_link,
    "interactive-normal" => interactive_normal,
    "interactive-hover" => interactive_hover,
    "interactive-active" => interactive_active,
    "interactive-muted" => interactive_muted,
    "accent" => accent,
    "accent-hover" => accent_hover,
    "accent-active" => accent_active,
    "on-accent" => on_accent,
    "accent-text" => accent_text,
    "focus-ring" => focus_ring,
    "green" => green,
    "yellow" => yellow,
    "red" => red,
    "success-fill" => success_fill,
    "danger-fill" => danger_fill,
    "danger-fill-hover" => danger_fill_hover,
    "text-positive" => text_positive,
    "text-warning" => text_warning,
    "text-danger" => text_danger,
    "scrollbar-thin-thumb" => scrollbar_thumb,
}

impl ThemeTokens {
    /// The theme the user made from the built-in theme `base` with the
    /// colours that `set` names.
    #[must_use]
    pub fn own(base: &str, set: impl Fn(&str) -> Option<Hsla>) -> Self {
        let mut tokens = Self::for_setting(base, true);
        let k = &mut tokens.colors;
        let picked = |k: &mut Colors, names: &[&str]| {
            let mut any = false;
            for name in names {
                if let (Some(value), Some(slot)) = (set(name), k.named_mut(name)) {
                    any |= *slot != value;
                    *slot = value;
                }
            }
            any
        };
        let surfaces: Vec<&str> = PICKED
            .into_iter()
            .filter(|n| !["accent", "text-link"].contains(n))
            .collect();
        let light = k.is_light();
        if picked(k, &surfaces) {
            if k.is_light() != light {
                k.take_signals(&if light {
                    palettes::dark()
                } else {
                    palettes::light()
                });
            }
            k.follow_surfaces();
        }
        if picked(k, &["accent"]) {
            k.follow_accent();
        }
        picked(k, Colors::NAMES);
        tokens.name = OWN_THEME;
        tokens.own_accent = tokens.colors.accent;
        tokens
    }
}

impl Colors {
    /// Whether dark text belongs on the chat.
    #[must_use]
    pub fn is_light(&self) -> bool {
        let chat = rgb8(self.bg_primary);
        ratio(chat, [0.; 3]) > ratio(chat, [255.; 3])
    }

    /// The colours that mean something, from a palette whose surfaces are as
    /// light as these.
    fn take_signals(&mut self, from: &Self) {
        self.green = from.green;
        self.yellow = from.yellow;
        self.red = from.red;
        self.success_fill = from.success_fill;
        self.danger_fill = from.danger_fill;
        self.danger_fill_hover = from.danger_fill_hover;
        self.text_positive = from.text_positive;
        self.text_warning = from.text_warning;
        self.text_danger = from.text_danger;
        self.text_link = from.text_link;
        self.accent_text = from.accent_text;
        self.focus_ring = from.focus_ring;
    }

    /// Hover colours, borders and quiet texts between the surfaces and the
    /// text.
    fn follow_surfaces(&mut self) {
        let (chat, text, muted) = (
            rgb8(self.bg_primary),
            rgb8(self.text_normal),
            rgb8(self.text_muted),
        );
        let strong = if self.is_light() { [0.; 3] } else { [255.; 3] };
        let toward = |from, to, weight| from_rgb8(mix(from, to, weight));
        self.bg_hover = toward(chat, rgb8(self.bg_input), 0.5);
        self.bg_active = self.bg_input;
        self.modifier_hover = self.text_normal.opacity(0.06);
        self.modifier_active = self.text_normal.opacity(0.1);
        self.modifier_selected = self.text_normal.opacity(0.14);
        self.border = toward(chat, text, 0.12);
        self.border_strong = toward(chat, text, 0.2);
        self.border_control = self.sign(toward(chat, text, 0.45));
        self.text_faint = self.quieter();
        self.text_micro = toward(muted, chat, 0.35);
        self.header_primary = toward(text, strong, 0.5);
        self.header_secondary = toward(text, muted, 0.5);
        self.channel_icon = self.text_faint;
        self.interactive_normal = self.header_secondary;
        self.interactive_hover = self.text_normal;
        self.interactive_active = self.header_primary;
        self.interactive_muted = toward(muted, chat, 0.5);
        self.scrollbar_thumb = self.border_control;
    }

    /// The muted text a step nearer to the chat, as far as it still reads.
    pub(super) fn quieter(&self) -> Hsla {
        let surfaces = [self.bg_primary, self.bg_secondary, self.bg_tertiary].map(rgb8);
        let muted = rgb8(self.text_muted);
        let faint = mix(muted, rgb8(self.bg_primary), 0.2);
        // Nothing helps where the quiet text itself does not.
        let read = reads(muted, &surfaces).then(|| clamp_text(faint, &surfaces));
        from_rgb8(read.flatten().unwrap_or(faint))
    }

    /// The accent's states and the text on it; as text it is made lighter or
    /// darker until it reads on every surface.
    fn follow_accent(&mut self) {
        let fill = Fill::of(self.accent);
        self.accent_hover = fill.hover;
        self.accent_active = fill.active;
        self.on_accent = fill.text;
        if let Some(text) = self.accent_as_text() {
            self.accent_text = text;
            self.focus_ring = text;
        }
    }

    /// The accent, as light or dark as text needs on every surface.
    pub(super) fn accent_as_text(&self) -> Option<Hsla> {
        let surfaces = [
            self.bg_primary,
            self.bg_secondary,
            self.bg_tertiary,
            self.bg_input,
        ];
        clamp_text(rgb8(self.accent), &surfaces.map(rgb8)).map(from_rgb8)
    }

    /// Whether `text` reads on the chat.
    #[must_use]
    pub fn reads_on_chat(&self, text: Hsla) -> bool {
        ratio(rgb8(text), rgb8(self.bg_primary)) >= TEXT_MIN
    }
}

/// `#rrggbb`, or `#rrggbbaa` when it lets something through.
#[must_use]
pub fn to_hex(color: Hsla) -> String {
    let [r, g, b] = rgb8(color);
    let mut out = format!(
        "#{r:02x}{g:02x}{b:02x}",
        r = r as u8,
        g = g as u8,
        b = b as u8
    );
    if color.a < 1. {
        out += &format!("{:02x}", (color.a * 255.).round() as u8);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::c;
    use super::*;
    use crate::parse_hex;
    use crate::theme::Adjust;

    fn own(base: &str, set: &[(&str, u32)]) -> ThemeTokens {
        ThemeTokens::own(base, |name| {
            let (_, hex) = set.iter().find(|(n, _)| *n == name)?;
            Some(c(*hex))
        })
    }

    #[test]
    fn a_theme_that_sets_nothing_is_the_one_it_started_from() {
        for base in ["dark", "neon-glow", "midnight", "gunmetal", "light"] {
            let plain = ThemeTokens::by_name(base).unwrap();
            assert_eq!(own(base, &[]).colors, plain.colors);
            // As when it was exported whole and imported again.
            let whole = ThemeTokens::own("dark", |n| plain.colors.named(n));
            assert_eq!(whole.colors, plain.colors, "{base}");
        }
    }

    #[test]
    fn the_picked_colours_give_the_rest() {
        let k = own(
            "midnight",
            &[
                ("bg-primary", 0x1d1a26),
                ("bg-input", 0x2a2536),
                ("text-normal", 0xebe4f5),
                ("accent", 0xe58fd0),
                ("border", 0x123456),
            ],
        )
        .colors;
        assert_eq!(k.bg_active, c(0x2a2536));
        assert_eq!(k.interactive_hover, c(0xebe4f5));
        assert_eq!(k.border, c(0x123456), "named by the theme itself");
        assert_eq!(rgb8(k.on_accent), [0.; 3]);
        assert!(k.reads_on_chat(k.accent_text));
        assert!(follows("bg-active", "bg-input") && follows("on-accent", "accent"));
        assert!(!follows("on-accent", "bg-input") && !follows("text-normal", "bg-input"));
    }

    /// Edge case: a light theme made from a dark one, with High contrast on.
    #[test]
    fn a_light_theme_from_a_dark_one_still_reads() {
        let set = [
            ("bg-primary", 0xf7f0e3),
            ("bg-secondary", 0xefe5d2),
            ("bg-tertiary", 0xe6d9c0),
            ("bg-input", 0xffffff),
            ("text-normal", 0x3a2f25),
            ("text-muted", 0x6b5b4a),
            ("accent", 0xb4531f),
        ];
        let paper = own("gunmetal", &set);
        let k = &paper.colors;
        for text in [k.text_link, k.text_danger, k.text_positive, k.accent_text] {
            assert!(k.reads_on_chat(text), "{}", to_hex(text));
        }
        let high = paper.adjusted(Adjust {
            high_contrast: true,
            ..Adjust::default()
        });
        let h = &high.colors;
        for text in [h.text_normal, h.text_muted, h.accent_text] {
            assert!(h.reads_on_chat(text), "{}", to_hex(text));
        }
    }

    #[test]
    fn a_colour_is_written_as_it_is_read() {
        for hex in ["#e58fd0", "#00c8ff14", "#000000"] {
            assert_eq!(to_hex(parse_hex(hex).unwrap()), hex);
        }
    }
}
