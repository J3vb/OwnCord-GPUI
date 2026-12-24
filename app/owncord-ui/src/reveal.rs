//! Scrolls a part of a page into view when the user would not see it
//! otherwise: a refusal that appears, or what the keyboard went to.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, Bounds, Div, FocusHandle, InteractiveElement as _, MouseButton, ParentElement as _,
    Pixels, ScrollHandle, SharedString, Styled as _, Window, canvas, px,
};

/// Space kept around what is scrolled into view.
const MARGIN: Pixels = px(12.);

/// A scrolling page with parts that can be brought into view.
#[derive(Clone, Default)]
pub struct Reveal {
    scroll: ScrollHandle,
    wanted: Rc<Cell<bool>>,
    lines: Rc<RefCell<Vec<SharedString>>>,
    /// The parts the keyboard can go to, what has it since when the page
    /// moved for it, and whether the marked part decides in this draw.
    parts: Rc<RefCell<HashMap<SharedString, FocusHandle>>>,
    focused: Rc<RefCell<Option<FocusHandle>>>,
    marked: Rc<Cell<bool>>,
}

impl Reveal {
    /// The handle the scrolling element tracks.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The next draw brings the marked part into view.
    pub fn ask(&self) {
        self.wanted.set(true);
    }

    /// The same when `lines`, the text of the marked part in this draw, are
    /// not those of the last one.
    pub fn follow(&self, lines: &[SharedString]) {
        if *self.lines.borrow() != lines {
            self.wanted.set(!lines.is_empty());
            *self.lines.borrow_mut() = lines.to_vec();
        }
    }

    /// `el` as the part to bring into view.
    pub fn mark(&self, el: Div) -> Div {
        let (scroll, wanted) = (self.scroll.clone(), Rc::clone(&self.wanted));
        let marked = Rc::clone(&self.marked);
        watched(el, move |bounds, window, cx| {
            if !wanted.take() {
                return;
            }
            marked.set(true);
            let marked = Rc::clone(&marked);
            window.defer(cx, move |_, _| marked.set(false));
            show(&scroll, bounds, window, cx);
        })
    }

    /// `el` as the part `id`, which comes into view when something in it gets
    /// the keyboard. The marked part goes first, and a press of the mouse
    /// moves nothing: what is pressed stays under the pointer.
    pub fn part(&self, id: impl Into<SharedString>, el: Div, cx: &App) -> Div {
        let id = id.into();
        let mut parts = self.parts.borrow_mut();
        let own = (parts.entry(id.clone()))
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let scroll = self.scroll.clone();
        let (focused, marked) = (Rc::clone(&self.focused), Rc::clone(&self.marked));
        let el = (el.track_focus(&own))
            .debug_selector(move || id.to_string())
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        watched(el, move |bounds, window, cx| {
            let now = window.focused(cx);
            if *focused.borrow() == now || !own.contains_focused(window, cx) {
                return;
            }
            focused.replace(now);
            let pressed =
                !window.last_input_was_keyboard() && bounds.contains(&window.mouse_position());
            if !marked.get() && !pressed {
                show(&scroll, bounds, window, cx);
            }
        })
    }

    /// The parts the keyboard is in (tests).
    pub fn focused(&self, window: &Window, cx: &App) -> Vec<SharedString> {
        let parts = self.parts.borrow();
        let has = |own: &FocusHandle| own.contains_focused(window, cx);
        (parts.iter().filter(|(_, own)| has(own)))
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// `el`, whose place `drawn` hears at each draw.
fn watched(el: Div, drawn: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> Div {
    let place = canvas(drawn, |_, (), _, _| {}).absolute().inset_0();
    el.relative().child(place)
}

/// Moves the page of `scroll` so that `part` is in sight.
fn show(scroll: &ScrollHandle, part: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let by = shift(scroll.bounds(), part);
    if by != px(0.) {
        let mut offset = scroll.offset();
        offset.y += by;
        scroll.set_offset(offset);
        window.defer(cx, |window, _| window.refresh());
    }
}

/// How far to move a page showing `view` so `part` is in sight: its end when
/// it fits, else its start. Zero when all of it shows.
fn shift(view: Bounds<Pixels>, part: Bounds<Pixels>) -> Pixels {
    let above = view.top() + MARGIN - part.top();
    let below = part.bottom() + MARGIN - view.bottom();
    if below > px(0.) {
        // Never past the part's start.
        (-below).max(above.min(px(0.)))
    } else {
        above.max(px(0.))
    }
}
