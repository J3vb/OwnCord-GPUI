//! Window chrome for the custom top bar (option D, D-27): a drag region and
//! the minimise, maximise and close buttons. The decoration details per
//! platform (snap layouts, resize edges, a fallback to OS decorations) are
//! design item 10.9-2.

use gpui::{
    App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, RenderOnce, StatefulInteractiveElement as _, Styled as _, Window,
    WindowControlArea, div, px,
};

use crate::kit::{IconName, icon};
use crate::theme::Theme;

/// Makes `el` a window drag area: dragging moves the window, a double
/// click maximises or restores it.
pub fn drag_area(id: impl Into<ElementId>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            if ev.click_count == 1 {
                window.start_window_move();
            }
        })
        .on_click(|ev: &ClickEvent, window, _| {
            if ev.click_count() == 2 {
                window.zoom_window();
            }
        })
}

/// The minimise, maximise and close buttons.
#[derive(IntoElement, Default)]
pub struct WindowControls;

fn control(
    id: &'static str,
    name: IconName,
    area: WindowControlArea,
    danger: bool,
    act: fn(&mut Window, &mut App),
    cx: &App,
) -> impl IntoElement {
    let c = Theme::of(cx).colors;
    let hover = if danger {
        c.danger_fill
    } else {
        c.modifier_hover
    };
    div()
        .id(id)
        .w(px(46.))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(c.interactive_normal)
        .window_control_area(area)
        .hover(move |s| s.bg(hover))
        .on_click(move |_, window, cx| act(window, cx))
        .child(icon(name).size(px(16.)))
}

impl RenderOnce for WindowControls {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id("window-controls")
            .flex()
            .h_full()
            .child(control(
                "window-minimize",
                IconName::WindowMinimize,
                WindowControlArea::Min,
                false,
                |w, _| w.minimize_window(),
                cx,
            ))
            .child(control(
                "window-maximize",
                IconName::WindowMaximize,
                WindowControlArea::Max,
                false,
                |w, _| w.zoom_window(),
                cx,
            ))
            .child(control(
                "window-close",
                IconName::WindowClose,
                WindowControlArea::Close,
                true,
                |w, _| w.remove_window(),
                cx,
            ))
    }
}
