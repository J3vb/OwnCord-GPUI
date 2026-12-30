//! The outline of a slider: the kit draws the part past the thumb only a
//! little apart from the page.

use gpui::{
    App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window,
    div, rems,
};
use gpui_kit::component::slider::Slider;

use super::SliderField;
use crate::theme::Theme;

/// The height of the kit's bar.
const BAR: f32 = 0.375;

impl SliderField {
    /// The element, which takes no input unless it is `enabled`.
    pub fn render_when(&self, enabled: bool) -> impl IntoElement + use<> {
        Lined(Slider::new(&self.state).disabled(!enabled))
    }
}

/// A slider as wide as its parent, in an outline.
#[derive(IntoElement)]
pub(super) struct Lined(pub(super) Slider);

impl RenderOnce for Lined {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let outline = div()
            .debug_selector(|| "slider-outline".into())
            .w_full()
            .h(rems(BAR))
            .rounded_full()
            .border_1()
            .border_color(Theme::of(cx).colors.border_control);
        let behind = div().absolute().inset_0().flex().items_center();
        div()
            .relative()
            .flex()
            .flex_1()
            .w_full()
            .child(behind.child(outline))
            .child(self.0)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Context, Render, TestAppContext, px, size};

    use super::*;

    struct Page(SliderField);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let slider = div().debug_selector(|| "slider".into()).w(px(200.));
            div().size_full().child(slider.child(self.0.render()))
        }
    }

    /// The whole way of the thumb is outlined, at the height of the bar.
    #[gpui::test]
    fn a_slider_is_outlined_along_its_bar(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let (_, _, mut vcx) = crate::testing::open_window(cx, size(px(400.), px(100.)), |_, cx| {
            let slider = SliderField::new(0, 100, 1, 0, cx);
            cx.new(|_| Page(slider))
        });
        vcx.run_until_parked();
        let slider = vcx.debug_bounds("slider").unwrap();
        let outline = vcx.debug_bounds("slider-outline").unwrap();
        assert_eq!(outline.size.width, slider.size.width);
        assert_eq!(outline.center(), slider.center());
        assert!(outline.size.height < slider.size.height);
    }
}
