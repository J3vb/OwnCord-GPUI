//! The ring of a button that has the keyboard: the line inside its edge that
//! rows and tabs have, on a filled button in the colour of its label. The
//! kit's own is a faint band outside the button, which a list or a scrolling
//! page around it cuts off.

use gpui::{
    AnyElement, App, Hsla, InteractiveElement as _, IntoElement, RenderOnce, Styled as _, Window,
};
use gpui_kit::component::FocusableExt as _;
use gpui_kit::component::button::Button as KitButton;

use super::{Button, ButtonKind};
use crate::row_focus::focus_ring_in;
use crate::theme::{Theme, ThemeTokens};

fn ring(kind: ButtonKind, t: &ThemeTokens) -> Hsla {
    match kind {
        ButtonKind::Primary => t.button().text,
        ButtonKind::Danger | ButtonKind::Success => t.colors.on_fill,
        ButtonKind::Secondary | ButtonKind::Ghost => t.colors.focus_ring,
    }
}

impl Button {
    fn ringed(self, cx: &App) -> KitButton {
        let ring = focus_ring_in(ring(self.kind, Theme::of(cx)));
        (self.inner.focus_ring(false)).focus_visible(move |s| s.shadow(ring))
    }

    /// What the kit builds around the button, such as its menu.
    pub(super) fn inside<E: IntoElement>(
        self,
        around: impl FnOnce(KitButton) -> E + 'static,
    ) -> impl IntoElement {
        Around {
            button: self,
            around: Box::new(|button| around(button).into_any_element()),
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.ringed(cx)
    }
}

/// Made when it is drawn, when the theme of the ring is known.
#[derive(IntoElement)]
struct Around {
    button: Button,
    around: Box<dyn FnOnce(KitButton) -> AnyElement>,
}

impl RenderOnce for Around {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        (self.around)(self.button.ringed(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Adjust;
    use crate::theme::contrast_of as contrast;

    #[test]
    fn the_ring_of_a_button_shows_in_every_theme() {
        for name in ["dark", "neon-glow", "midnight", "gunmetal", "light"] {
            for high_contrast in [false, true] {
                let t = ThemeTokens::by_name(name).unwrap().adjusted(Adjust {
                    high_contrast,
                    ..Adjust::default()
                });
                let c = t.colors;
                for (kind, fills) in [
                    (ButtonKind::Primary, vec![c.accent, c.accent_hover]),
                    (ButtonKind::Secondary, vec![c.bg_input]),
                    (ButtonKind::Danger, vec![c.danger_fill, c.danger_fill_hover]),
                    (ButtonKind::Success, vec![c.success_fill]),
                    (
                        ButtonKind::Ghost,
                        vec![c.bg_primary, c.bg_secondary, c.bg_tertiary],
                    ),
                ] {
                    for fill in fills {
                        let r = contrast(ring(kind, &t), fill);
                        assert!(r >= 3., "{name}: {kind:?} is {r:.2}");
                    }
                }
            }
        }
    }
}
