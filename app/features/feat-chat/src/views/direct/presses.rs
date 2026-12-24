//! Presses beside the dock's surfaces, which close them.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{App, Bounds, Context, MouseDownEvent, Pixels, Window};
use owncord_ui::kit::menu_focused;

use super::super::call_card::on_card;
use super::DirectDock;

impl DirectDock {
    /// A press outside the Direct panel closes it, unless it landed on the
    /// Direct button (whose click toggles it).
    pub(in super::super) fn press_outside_panel(
        &mut self,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.direct_bounds.get().contains(&ev.position)
            || on_card(ev.position, cx)
            || menu_focused(window, cx)
        {
            return;
        }
        // A Delete or Block confirm opened from the panel is over it: a press
        // on that dialog is not a click away from the panel (G-560).
        if self.request_confirm_open() || self.covered(cx) {
            return;
        }
        let open = self.models.read(cx).navigator.read(cx).direct_open();
        if open {
            self.toggle_direct(cx);
        }
    }

    /// Whether a dialog or the image viewer covers the window.
    fn covered(&self, cx: &App) -> bool {
        self.overlay.read(cx).depth() > 0
    }

    /// A press outside the popup minimises it (a click away, as Esc and the
    /// "-" button do), unless it landed on what shows or toggles it: its
    /// own tab, the Direct and "+N" buttons (whose clicks act on their own,
    /// G-402) and the panel and menu they open. A press on another tab
    /// minimises too, and that tab's click then shows its popup. A press on
    /// a dialog or the image viewer over the window is not a click away.
    pub(in super::super) fn press_outside_popup(
        &mut self,
        ev: &MouseDownEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let on = |b: &Rc<Cell<Bounds<Pixels>>>| b.get().contains(&ev.position);
        if self.covered(cx)
            || menu_focused(window, cx)
            || on_card(ev.position, cx)
            || self.drag.is_some()
            || self
                .tab_bounds
                .get()
                .is_some_and(|b| b.contains(&ev.position))
            || on(&self.direct_bounds)
            || on(&self.more_bounds)
            || on(&self.panel_bounds)
            || on(&self.menu_bounds)
        {
            return;
        }
        // The emoji picker of the popup's message box is over it: a press
        // there picks, and one elsewhere closes the picker only.
        let shell = self.shell.clone();
        if shell
            .read_with(cx, |s, _| s.picker_takes_press(ev.position))
            .unwrap_or(false)
        {
            return;
        }
        self.minimise(cx);
    }

    /// A press outside the "+N" menu closes it, unless it landed on its
    /// button.
    pub(in super::super) fn press_outside_more(
        &mut self,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.more_bounds.get().contains(&ev.position) {
            return;
        }
        self.more_open = false;
        cx.notify();
    }
}
