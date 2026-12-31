//! A colour field: `#rrggbb` as text, and a button that opens three sliders
//! (hue, saturation, lightness) to mix one. It stands in for the current
//! client's `<input type="color">` (J3vb/OwnCord
//! `Client/src/features/settings/AccountBanner.ts` and `AppearanceTab.ts`).
//! The kit's own colour picker has an opacity slider, which no colour here
//! can store.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, Context, Hsla, InteractiveElement as _, IntoElement, MouseDownEvent, MouseUpEvent,
    ParentElement as _, Rgba, SharedString, Styled as _, Subscription, Window, canvas, div, hsla,
    linear_color_stop, linear_gradient, px, transparent_black,
};

use crate::fonts::mono_font;
use crate::kit::{FieldEvent, SliderField, TextField, swatch_popover};
use crate::text::{Key, Text};
use crate::theme::{Theme, parse_hex};

/// The colour in `text`: `#rrggbb` once six digits are in it (with or
/// without the `#`), empty for an empty field, `None` while it is neither.
#[must_use]
pub fn typed_color(text: &str) -> Option<String> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.is_empty() {
        return Some(String::new());
    }
    (hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

/// The sliders' whole numbers as a colour: degrees, percent, percent.
#[expect(clippy::cast_precision_loss, reason = "at most 360")]
fn mixed([h, s, l]: [i64; 3]) -> Hsla {
    hsla(h as f32 / 360., s as f32 / 100., l as f32 / 100., 1.)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a byte"
)]
fn hex(color: Hsla) -> String {
    let c = Rgba::from(color);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a colour's parts are 0 to 1"
)]
fn parts(color: Hsla) -> [i64; 3] {
    let whole = |v: f32, max: f32| (v * max).round() as i64;
    [
        whole(color.h, 360.),
        whole(color.s, 100.),
        whole(color.l, 100.),
    ]
}

/// The mixer's start while no colour is set, as the current client's.
const START: &str = "#5865f2";

/// The field's state.
#[derive(Debug, Clone)]
pub struct ColorField {
    text: TextField,
    sliders: [SliderField; 3],
    /// A mouse button is down.
    held: Rc<Cell<bool>>,
    /// The line about a wrong colour shows.
    said: Rc<Cell<bool>>,
}

impl ColorField {
    /// An empty field with `placeholder`.
    pub fn new(placeholder: Text, window: &mut Window, cx: &mut App) -> Self {
        let [h, s, l] = parts(parse_hex(START).unwrap_or_default());
        Self {
            text: TextField::new(placeholder, false, window, cx),
            sliders: [
                SliderField::new(0, 360, 1, h, cx),
                SliderField::new(0, 100, 1, s, cx),
                SliderField::new(0, 100, 1, l, cx),
            ],
            held: Rc::default(),
            said: Rc::default(),
        }
    }

    /// Shows `color` (`#rrggbb`, empty for none).
    pub fn set_value(&self, color: &str, window: &mut Window, cx: &mut App) {
        if self.text.value(cx) != color {
            self.text.set_value(color.to_owned(), window, cx);
        }
        self.follow(color, window, cx);
    }

    fn at(&self, cx: &App) -> [i64; 3] {
        [0, 1, 2].map(|i| self.sliders[i].value(cx))
    }

    /// Moves the sliders to `color`. A colour they already stand for is left
    /// alone: a grey has no hue of its own and would throw theirs away.
    fn follow(&self, color: &str, window: &mut Window, cx: &mut App) {
        if hex(mixed(self.at(cx))) == color {
            return;
        }
        let Some(color) = parse_hex(color) else {
            return;
        };
        for (slider, value) in self.sliders.iter().zip(parts(color)) {
            slider.set_value(value, window, cx);
        }
    }

    /// Calls `f` with each whole colour typed or mixed (empty: cleared).
    /// It may repeat the colour that shows already.
    pub fn subscribe<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, &str, &mut Window, &mut Context<T>) + 'static,
    ) -> Vec<Subscription> {
        let f = Rc::new(f);
        let (field, on_text) = (self.clone(), Rc::clone(&f));
        let mut subs =
            vec![
                self.text
                    .subscribe(window, cx, move |this, _: FieldEvent, window, cx| {
                        if let Some(color) = typed_color(&field.text.value(cx)) {
                            field.follow(&color, window, cx);
                            on_text(this, &color, window, cx);
                        }
                    }),
            ];
        for slider in &self.sliders {
            let (field, f) = (self.clone(), Rc::clone(&f));
            subs.push(slider.subscribe(window, cx, move |this, _, window, cx| {
                let color = hex(mixed(field.at(cx)));
                field.text.set_value(color.clone(), window, cx);
                f(this, &color, window, cx);
            }));
        }
        subs
    }

    /// The field; `id` names it and its parts (`<id>-mix`, `<id>-field`).
    /// Left with something that is no colour, it says what one looks like
    /// (`<id>-problem`).
    pub fn render(&self, id: &'static str, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let c = t.colors;
        let typed = typed_color(&self.text.value(cx));
        // The line moves what is under it, which must not get away from the
        // click that leaves the field.
        let wrong = typed.is_none()
            && !self.text.is_focused(window, cx)
            && (self.said.get() || !self.held.get());
        self.said.set(wrong);
        let shown = typed.and_then(|v| parse_hex(&v));
        let swatch = div()
            .debug_selector(move || format!("{id}-mix"))
            .size(px(18.))
            .rounded(px(3.))
            .border_1()
            .border_color(c.border_strong)
            .bg(shown.unwrap_or_else(transparent_black));
        let field = self.clone();
        let mix = swatch_popover(
            SharedString::from(format!("{id}-mix")),
            swatch,
            Text::new(Key::ColorMix),
            move |cx| field.mixer(id, cx),
        );
        let field = div()
            .debug_selector(move || id.into())
            .w(px(148.))
            .h(px(32.))
            .pl(px(4.))
            .flex()
            .items_center()
            .border_1()
            .border_color(if wrong {
                c.text_danger
            } else {
                c.border_control
            })
            .rounded(t.radius.sm)
            .bg(c.bg_input)
            .child(mix)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono_font())
                    .child(self.text.render_plain(format!("{id}-field").into())),
            );
        let problem = wrong.then(|| {
            div()
                .debug_selector(move || format!("{id}-problem"))
                .text_size(t.text.xs)
                .text_color(c.text_danger)
                .child(Text::new(Key::ColorWrong).resolve())
        });
        div()
            .w(px(148.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(field.child(self.watch_mouse()))
            .children(problem)
    }

    /// Keeps `held`, wherever the mouse is.
    fn watch_mouse(&self) -> impl IntoElement + use<> {
        let (down, up) = (Rc::clone(&self.held), Rc::clone(&self.held));
        let watch = move |_, (), window: &mut Window, _: &mut App| {
            window.on_mouse_event(move |_: &MouseDownEvent, _, _, _| down.set(true));
            window.on_mouse_event(move |_: &MouseUpEvent, _, window, _| {
                if up.take() {
                    window.refresh();
                }
            });
        };
        canvas(|_, _, _| (), watch).absolute().size_0()
    }

    /// The three sliders, each over the colours it runs through.
    fn mixer(&self, id: &'static str, cx: &App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let c = t.colors;
        let [h, s, l] = self.at(cx);
        let stops: [Vec<Hsla>; 3] = [
            (0..=6).map(|i| mixed([i * 60, 100, 50])).collect(),
            vec![mixed([h, 0, l]), mixed([h, 100, l])],
            vec![mixed([h, s, 0]), mixed([h, s, 50]), mixed([h, s, 100])],
        ];
        let labels = [Key::ColorHue, Key::ColorSaturation, Key::ColorLightness];
        let rows = self
            .sliders
            .iter()
            .zip(stops)
            .zip(labels)
            .enumerate()
            .map(|(i, ((slider, stops), label))| {
                let bands = stops.windows(2).map(|pair| {
                    div().flex_1().h_full().bg(linear_gradient(
                        90.,
                        linear_color_stop(pair[0], 0.),
                        linear_color_stop(pair[1], 1.),
                    ))
                });
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .w(px(72.))
                            .flex_none()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(Text::new(label).resolve()),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("{id}-slider-{i}"))
                            .relative()
                            .flex_1()
                            .h(px(26.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .h(px(10.))
                                    .flex()
                                    .rounded(px(3.))
                                    .overflow_hidden()
                                    .children(bands.collect::<Vec<_>>()),
                            )
                            .child(div().flex_1().child(slider.render_bare())),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .debug_selector(move || format!("{id}-mixer"))
            .w(px(280.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_color_counts_once_it_is_whole() {
        assert_eq!(typed_color("#FF7a45").as_deref(), Some("#ff7a45"));
        assert_eq!(typed_color(" ff7a45 ").as_deref(), Some("#ff7a45"));
        assert_eq!(typed_color("").as_deref(), Some(""), "none");
        for part in ["#ff7", "ff7a4", "ff7a45a", "zzzzzz", "é7a45"] {
            assert_eq!(typed_color(part), None, "{part}");
        }
    }

    #[test]
    fn the_sliders_cover_every_color_closely() {
        for color in ["#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff"] {
            assert_eq!(hex(mixed(parts(parse_hex(color).unwrap()))), color);
        }
        let near = Rgba::from(mixed(parts(parse_hex("#c0506f").unwrap())));
        let want = Rgba::from(parse_hex("#c0506f").unwrap());
        for (a, b) in [(near.r, want.r), (near.g, want.g), (near.b, want.b)] {
            assert!((a - b).abs() < 0.02, "{near:?} {want:?}");
        }
    }
}
