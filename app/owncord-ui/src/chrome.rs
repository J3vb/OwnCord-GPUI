//! Window chrome for the custom top bar (option D, D-27), over gpui-kit's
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

/// Window options for a window that draws the top bar itself.
pub fn window_options() -> WindowOptions {
    WindowOptions {
        window_decorations: Some(WindowDecorations::Client),
        ..TitleBar::window_options()
    }
}

/// Asks the platform for client-side decorations (some Wayland compositors
/// refuse; then the system frame stays and the bar still works).
pub fn request_client_decorations(window: &mut Window) {
    window.request_decorations(WindowDecorations::Client);
}

/// What is drawn right under the [`TopBar`] of every screen, over its whole
/// width.
struct UnderTopBar(AnyView);

impl Global for UnderTopBar {}

/// Draws `view` right under the [`TopBar`] of every screen; what is below
/// moves down by its height.
pub fn set_under_top_bar(view: AnyView, cx: &mut App) {
    cx.set_global(UnderTopBar(view));
}

/// What is drawn under the form of the sign-in screen.
struct UnderSignIn(AnyView);

impl Global for UnderSignIn {}

/// Draws `view` under the form of the sign-in screen.
pub fn set_under_sign_in(view: AnyView, cx: &mut App) {
    cx.set_global(UnderSignIn(view));
}

/// What [`set_under_sign_in`] put there.
pub fn under_sign_in(cx: &App) -> Option<AnyView> {
    cx.try_global::<UnderSignIn>().map(|u| u.0.clone())
}

/// The top bar: children fill the drag area; the window buttons follow.
#[derive(IntoElement)]
pub struct TopBar {
    inner: TitleBar,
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
        }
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
            .children(under)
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
