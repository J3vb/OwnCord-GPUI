//! `OverlayHost` (section 10.1): one stack for every modal, popover and
//! prompt of a window, drawn above the shell. The top overlay takes focus;
//! Escape or a click on the scrim dismisses it when it allows that.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyView, App, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyBinding,
    MouseButton, MouseDownEvent, ParentElement as _, Render, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, Window, actions, div,
};
use gpui_kit::base::FocusTrapElement as _;

use crate::scroll_bar::{Bar, WithBar as _};
use crate::theme::Theme;

actions!(
    overlay,
    [
        /// Dismisses the top overlay.
        DismissOverlay
    ]
);

/// The key context of the overlay layer.
pub const OVERLAY_CONTEXT: &str = "Overlay";

/// Registers the overlay key bindings.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "escape",
        DismissOverlay,
        Some(OVERLAY_CONTEXT),
    )]);
}

/// Called when the user dismisses an overlay.
pub type OnDismiss = Box<dyn FnOnce(&mut Window, &mut App)>;

struct Overlay {
    view: AnyView,
    on_dismiss: Option<OnDismiss>,
    /// What had the focus when it was shown.
    back: Option<FocusHandle>,
    /// A click on the scrim leaves it open.
    keep_on_scrim: bool,
    /// It leaves the top bar in use.
    below_top_bar: bool,
    /// Where it is scrolled to, in a window smaller than it is.
    scroll: ScrollHandle,
}

/// The overlay stack of one window.
pub struct OverlayHost {
    stack: Vec<Overlay>,
    focus: FocusHandle,
    held: bool,
}

impl std::fmt::Debug for OverlayHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayHost")
            .field("depth", &self.stack.len())
            .finish_non_exhaustive()
    }
}

impl OverlayHost {
    /// An empty host.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            stack: Vec::new(),
            focus: cx.focus_handle(),
            held: false,
        }
    }

    /// Overlays shown.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// Shows `view` on top and moves focus to the overlay layer. With
    /// `on_dismiss`, Escape and a scrim click close it and call it; without,
    /// only the overlay's own actions close it (through [`Self::close_top`]).
    pub fn push(
        &mut self,
        view: AnyView,
        on_dismiss: Option<OnDismiss>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = window.focused(cx);
        self.stack.push(Overlay {
            view,
            on_dismiss,
            back,
            keep_on_scrim: false,
            below_top_bar: false,
            scroll: ScrollHandle::new(),
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// A click on the scrim leaves the top overlay open: it holds what the
    /// user typed. Escape still closes it.
    pub fn keep_on_scrim(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.keep_on_scrim = true;
        }
    }

    /// The top overlay leaves the top bar in use: it is about the server
    /// shown, and the user may want another one.
    pub fn leave_top_bar(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.below_top_bar = true;
        }
    }

    /// What is under the overlays changed and `focus` wants the keyboard:
    /// it gets it when the last overlay closes. `false` when none is open.
    pub fn return_to(&mut self, focus: FocusHandle) -> bool {
        match self.stack.first_mut() {
            Some(lowest) => {
                lowest.back = Some(focus);
                true
            }
            None => false,
        }
    }

    /// While held, Escape and a scrim click leave the overlays open: a step
    /// that cannot be taken back runs in the top one.
    pub fn hold(&mut self, held: bool) {
        self.held = held;
    }

    /// Closes the top overlay without calling its dismiss handler.
    pub fn close_top(&mut self, cx: &mut Context<Self>) {
        if self.stack.pop().is_some() {
            cx.notify();
        }
    }

    /// Closes the overlay showing `view` without calling its dismiss
    /// handler. From the top, the focus goes back to what had it; from
    /// under another overlay, the one above now returns it there. Returns
    /// whether it was shown.
    pub fn close(
        &mut self,
        view: gpui::EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) = self.stack.iter().position(|o| o.view.entity_id() == view) else {
            return false;
        };
        let closed = self.stack.remove(at);
        match self.stack.get_mut(at) {
            Some(above) => above.back = closed.back,
            None => {
                if let Some(back) = &closed.back {
                    window.focus(back, cx);
                }
            }
        }
        cx.notify();
        true
    }

    /// Closes the overlay showing `view`, wherever it is in the stack,
    /// without calling its dismiss handler. Returns whether it was shown.
    pub fn close_view(&mut self, view: gpui::EntityId, cx: &mut Context<Self>) -> bool {
        let before = self.stack.len();
        self.stack.retain(|o| o.view.entity_id() != view);
        let closed = self.stack.len() != before;
        if closed {
            cx.notify();
        }
        closed
    }

    /// Closes every overlay.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.stack.is_empty() {
            self.stack.clear();
            cx.notify();
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dismissable = self.stack.last().is_some_and(|o| o.on_dismiss.is_some());
        if !dismissable || self.held {
            return;
        }
        if let Some(Overlay {
            on_dismiss: Some(f),
            back,
            ..
        }) = self.stack.pop()
        {
            if let Some(back) = &back {
                window.focus(back, cx);
            }
            cx.notify();
            // After this update, so the handler may update the host again.
            window.defer(cx, f);
        }
    }
}

impl Render for OverlayHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(top) = self.stack.last() else {
            return div().id("overlay-host").into_any_element();
        };
        let t = Theme::of(cx);
        let scrim = t.colors.bg_overlay;
        // With the server tabs under it.
        let bar = t.layout.above_panels(window.viewport_size()) - t.layout.frame_gap;
        div()
            .key_context(OVERLAY_CONTEXT)
            .absolute()
            .inset_0()
            .when(top.below_top_bar, |d| d.top(bar))
            .child(crate::toast::under_dialog())
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("overlay-scrim")
                    .absolute()
                    .inset_0()
                    // What is behind takes no press, hover or right click.
                    .occlude()
                    .bg(scrim)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            let keep = this.stack.last().is_some_and(|o| o.keep_on_scrim);
                            // The second press of the double click that
                            // opened the dialog is not one beside it.
                            if ev.click_count < 2 && !keep {
                                this.dismiss(window, cx);
                            }
                        }),
                    ),
            )
            // As large as the overlay, and never larger than the window:
            // the rest is reached by scrolling.
            .child(
                div()
                    .id("overlay-top")
                    .occlude()
                    .max_w_full()
                    .max_h_full()
                    .overflow_y_scroll()
                    .child(top.view.clone())
                    .with_bar_of(&top.scroll, Bar::Page),
            )
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| this.dismiss(window, cx)))
            // Tab stays in the dialog.
            .focus_trap("overlay-host", &self.focus)
            .into_any_element()
    }
}
