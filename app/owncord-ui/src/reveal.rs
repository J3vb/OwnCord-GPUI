//! Scrolls one part of a page into view when it appears: a refusal that the
//! user would not see otherwise.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{Bounds, Div, ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _};
use gpui::{canvas, px};

/// Space kept around what is scrolled into view.
const MARGIN: Pixels = px(12.);

/// A scrolling page with one part that can be brought into view.
#[derive(Clone, Default)]
pub struct Reveal {
    scroll: ScrollHandle,
    wanted: Rc<Cell<bool>>,
    lines: Rc<RefCell<Vec<SharedString>>>,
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
        el.relative().child(
            canvas(
                move |bounds, window, cx| {
                    if !wanted.take() {
                        return;
                    }
                    let by = shift(scroll.bounds(), bounds);
                    if by != px(0.) {
                        let mut offset = scroll.offset();
                        offset.y += by;
                        scroll.set_offset(offset);
                        window.defer(cx, |window, _| window.refresh());
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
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
