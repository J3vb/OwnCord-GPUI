//! What is drawn over a picture: a label, a star, a play button.
//!
//! The dark film under it is the same in every theme, light ones too, so
//! its text never takes the theme's own text colour.

use gpui::{App, Div, Hsla, InteractiveElement as _, Stateful, Styled};

use crate::pressable;

use super::{Colors, Theme};

/// `el` on the dark film, with text that reads on it in every theme.
pub fn over_picture<E: Styled>(el: E, cx: &App) -> E {
    let c = Theme::of(cx).colors;
    el.bg(c.bg_overlay).text_color(c.on_fill)
}

/// [`over_picture`] for a [`pressable`]: the film gets darker under the
/// pointer.
pub fn over_picture_button(el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let hover = hover_film(&Theme::of(cx).colors);
    pressable(over_picture(el, cx), cx).hover(move |s| s.bg(hover))
}

fn hover_film(c: &Colors) -> Hsla {
    let film = c.bg_overlay;
    film.alpha(f32::midpoint(film.a, 1.))
}

#[cfg(test)]
mod tests {
    use super::super::ThemeTokens;
    use super::super::contrast::{TEXT_MIN, mix, ratio, rgb8};
    use super::*;

    #[test]
    fn the_text_reads_on_a_white_and_on_a_black_picture_in_every_theme() {
        for name in ["dark", "neon-glow", "midnight", "gunmetal", "light"] {
            let c = ThemeTokens::by_name(name).unwrap().colors;
            for film in [c.bg_overlay, hover_film(&c)] {
                for picture in [[255.; 3], [0.; 3]] {
                    let under = mix(picture, rgb8(film), film.a.into());
                    let found = ratio(rgb8(c.on_fill), under);
                    assert!(found >= TEXT_MIN, "{name} on {picture:?}: {found}");
                }
            }
        }
    }
}
