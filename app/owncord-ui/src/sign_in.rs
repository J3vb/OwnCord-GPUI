//! The room of the sign-in screen (UI-179), and what stands under its form
//! when that is on a page of its own.

use gpui::{AnyView, App, Global, Pixels, Window, px};

/// Under this width the saved servers (400 px) and a form with readable
/// fields (320 px and its edges) do not fit side by side.
const SIDE_BY_SIDE: Pixels = px(800.);

/// Whether the sign-in screen is one page, with the list folded over the
/// form. The size is that after zooming.
pub fn is_narrow(window: &Window) -> bool {
    window.viewport_size().width < SIDE_BY_SIDE
}

struct BelowForm(AnyView);

impl Global for BelowForm {}

/// Gives the narrow sign-in screen `view` to show under its links.
pub fn set_below_form(view: AnyView, cx: &mut App) {
    cx.set_global(BelowForm(view));
}

/// What [`set_below_form`] gave.
pub fn below_form(cx: &App) -> Option<AnyView> {
    cx.try_global::<BelowForm>().map(|v| v.0.clone())
}
