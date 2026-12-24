//! The colours of chips and of the bar over a closed spoiler.

use gpui::{App, Hsla};

use super::{Chip, mix};
use crate::theme::{Colors, Theme};

/// How much of the text's colour the bar over a closed spoiler has, and that
/// bar under the mouse.
const SPOILER_BAR: f32 = 0.24;
const SPOILER_HOVER: f32 = 0.4;

/// The colours of the words and the ground of `chip` in a text of the colour
/// `normal`.
pub(crate) fn chip_colors(chip: Chip, normal: Hsla, cx: &App) -> (Hsla, Option<Hsla>) {
    let c = Theme::of(cx).colors;
    let boxed = |ink, tint, most| {
        let (ink, ground) = c.chip(ink, tint, most);
        (ink, Some(ground))
    };
    match chip {
        Chip::Mention { me: true } => boxed(c.text_warning, c.yellow, 0.28),
        Chip::Mention { me: false } => boxed(c.text_link, c.accent, 0.3),
        Chip::Channel => boxed(c.text_link, c.accent, 0.26),
        Chip::MessageLink | Chip::Invite => boxed(c.text_link, c.accent, 0.18),
        Chip::Role { me, color } => {
            let color = Theme::name_color(color, cx);
            let role = color.unwrap_or(if me { c.text_warning } else { c.text_link });
            let (tint, most) = if me {
                (c.yellow, 0.28)
            } else {
                (color.unwrap_or(c.accent), 0.25)
            };
            boxed(mix(role, c.text_normal, 0.65), tint, most)
        }
        Chip::Timestamp => (normal, Some(c.modifier_hover)),
        Chip::Edited => (c.text_muted, None),
    }
}

/// The bar over a closed spoiler, lighter while the mouse is on it.
pub(crate) fn spoiler_bar(hovered: bool, c: &Colors) -> Hsla {
    let share = if hovered { SPOILER_HOVER } else { SPOILER_BAR };
    c.text_normal.opacity(share)
}
