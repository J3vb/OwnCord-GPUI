//! Window chrome for the custom top bar (D-598), over gpui-kit's
//! `TitleBar` and `WindowBorder`: dragging, double-click maximise, the
//! platform's window-button layout (Linux reads the desktop's), the Linux
//! window menu, resize edges and the client-side shadow. Remaining details
//! per platform are design item 10.9-2.

use gpui::{
    AnyElement, AnyView, App, Global, InteractiveElement, IntoElement, MouseButton, ParentElement,
    RenderOnce, StyleRefinement, Styled, Window, WindowDecorations, WindowOptions, div,
};
use gpui_kit::component::{TitleBar, WindowBorder};

/// The key context of a signed-in server's screen, for the shortcuts any
/// feature adds to it.
pub const SHELL_CONTEXT: &str = "ServerShell";

/// The key context of the settings window.
pub const SETTINGS_CONTEXT: &str = "Settings";

/// Window options for a window that draws the top bar itself.
pub fn window_options() -> WindowOptions {
    WindowOptions {
        window_decorations: Some(WindowDecorations::Client),
        // A video beside the app the user works in keeps its rate. Nothing
        // is drawn while nothing changes, so an idle window costs nothing.
        inactive_frame_interval: None,
        ..TitleBar::window_options()
    }
}

/// Asks the platform for client-side decorations (some Wayland compositors
/// refuse; then the system frame stays and the bar still works).
pub fn request_client_decorations(window: &mut Window) {
    window.request_decorations(WindowDecorations::Client);
}

/// What stands under every [`TopBar`].
#[derive(Default)]
struct UnderTopBar(Vec<AnyView>);

impl Global for UnderTopBar {}

/// Shows `view` under the [`TopBar`] of every screen from now on: it pushes
/// the screen down, and the window buttons stay in their corner.
pub fn under_top_bar(view: impl Into<AnyView>, cx: &mut App) {
    cx.default_global::<UnderTopBar>().0.push(view.into());
}

/// What the [`TopBar`] of every screen shows besides the screen's own parts.
struct InTopBar(AnyView);

impl Global for InTopBar {}

/// Gives the [`TopBar`] of every screen `view` to show.
pub fn set_in_top_bar(view: AnyView, cx: &mut App) {
    cx.set_global(InTopBar(view));
}

/// What [`set_in_top_bar`] gave; each screen places it in its bar.
pub fn in_top_bar(cx: &App) -> Option<AnyView> {
    cx.try_global::<InTopBar>().map(|v| v.0.clone())
}

/// The top bar: children fill the drag area; the window buttons follow.
#[derive(IntoElement)]
pub struct TopBar {
    inner: TitleBar,
    second_row: Option<AnyElement>,
}

impl Default for TopBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TopBar {
    /// An empty top bar with window buttons.
    pub fn new() -> Self {
        Self {
            inner: TitleBar::new(),
            second_row: None,
        }
    }

    /// A row of its own under the drag area and the window buttons.
    #[must_use]
    pub fn second_row(mut self, row: Option<impl IntoElement>) -> Self {
        self.second_row = row.map(IntoElement::into_any_element);
        self
    }
}

impl Styled for TopBar {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl ParentElement for TopBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl RenderOnce for TopBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let under = cx.try_global::<UnderTopBar>().map(|u| u.0.clone());
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(self.inner)
            .children(self.second_row)
            .children(under.unwrap_or_default())
    }
}

/// A clickable element inside the [`TopBar`]. The bar is the window's drag
/// area, so on Windows a press inside it arrives through the caption hit
/// test: unless an element handles the press, the system starts a window
/// move and swallows the release, and the click never happens (G-380).
pub trait TopBarControl: InteractiveElement + Sized {
    /// Takes left presses so they reach the element instead of moving the
    /// window.
    fn top_bar_control(self) -> Self {
        self.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }
}

impl<E: InteractiveElement> TopBarControl for E {}

/// The window frame: resize edges and, on Linux, the shadow around a
/// client-decorated window.
pub fn window_frame() -> WindowBorder {
    WindowBorder::new()
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext, prelude::*, px, size};

    use super::*;

    struct Notice;

    impl Render for Notice {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().debug_selector(|| "notice".into()).h(px(30.))
        }
    }

    struct Screen;

    impl Render for Screen {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let bar = div().debug_selector(|| "in-bar".into()).h_full();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(TopBar::new().h(px(40.)).child(bar))
                .child(div().debug_selector(|| "screen".into()).flex_1())
        }
    }

    #[test]
    fn a_window_without_the_focus_draws_at_every_rate() {
        assert_eq!(window_options().inactive_frame_interval, None);
    }

    #[gpui::test]
    fn a_notice_stands_between_the_top_bar_and_the_screen(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            let notice = cx.new(|_| Notice);
            under_top_bar(notice, cx);
        });
        let (_, _, mut vcx) =
            crate::testing::open_window(cx, size(px(400.), px(300.)), |_, cx| cx.new(|_| Screen));
        vcx.run_until_parked();
        let notice = vcx.debug_bounds("notice").unwrap();
        assert!(vcx.debug_bounds("in-bar").unwrap().bottom() <= notice.top());
        assert_eq!(notice.size.width, px(400.));
        assert_eq!(vcx.debug_bounds("screen").unwrap().top(), notice.bottom());
    }
}
