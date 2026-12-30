//! One setting and the card that holds several, the current client's
//! `.setting-row` and `.settings-section`
//! (`Client/src/styles/app/deck-settings.css` in J3vb/OwnCord).

use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};

use crate::theme::Theme;

/// A row: the label, and a line under it, left of `control`; `under` puts
/// the control under them, where that is too narrow.
pub fn setting_row(
    label: impl IntoElement,
    description: Option<AnyElement>,
    control: impl IntoElement,
    under: bool,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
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
                    .child(label),
            )
            .children(description.map(|d| {
                div()
                    .mt(px(2.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(d)
            })),
    )
    .child(if under {
        control.flex().flex_col().items_start()
    } else {
        control.flex_none()
    })
    .into_any_element()
}

/// A bordered card under a heading strip, with a line between its rows.
/// `heading` comes in capitals; `aside` sits at the right end of the strip.
pub fn section_card(
    heading: impl IntoElement,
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
                .py(px(4.))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_x(px(12.))
                .gap_y(px(4.))
                .border_b_1()
                .border_color(c.border)
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(heading)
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

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Bounds, Context, InteractiveElement as _, Pixels, Render, TestAppContext,
        Window, size,
    };

    use super::*;

    fn mark(name: &'static str) -> gpui::Div {
        let sized = div().w(px(40.)).h(px(20.));
        sized.debug_selector(move || name.into())
    }

    struct Page(bool);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let rows = [("label", "control"), ("next", "other")]
                .map(|(label, control)| setting_row(mark(label), None, mark(control), self.0, cx));
            let card = section_card(
                mark("heading"),
                Some(mark("aside").into_any_element()),
                rows,
                cx,
            );
            div().w(px(300.)).child(card)
        }
    }

    fn drawn(cx: &mut TestAppContext, under: bool) -> [Bounds<Pixels>; 5] {
        crate::testing::init(cx);
        let (_, _, mut vcx) = crate::testing::open_window(cx, size(px(400.), px(300.)), |_, cx| {
            cx.new(|_| Page(under))
        });
        vcx.run_until_parked();
        ["heading", "aside", "label", "control", "next"].map(|n| vcx.debug_bounds(n).unwrap())
    }

    #[gpui::test]
    fn the_control_is_at_the_right_of_its_label(cx: &mut TestAppContext) {
        let [heading, aside, label, control, next] = drawn(cx, false);
        assert_eq!(control.center().y, label.center().y);
        assert!(control.left() > label.right());
        assert!(next.top() > label.bottom());
        assert!(label.top() > heading.bottom());
        assert!(aside.left() > heading.right());
    }

    #[gpui::test]
    fn a_narrow_row_has_the_control_under_its_label(cx: &mut TestAppContext) {
        let [.., label, control, next] = drawn(cx, true);
        assert!(control.top() > label.bottom());
        assert_eq!(control.left(), label.left());
        assert!(next.top() > control.bottom());
    }
}
