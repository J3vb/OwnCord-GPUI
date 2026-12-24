//! The keyboard on a virtual list, which draws only the rows in view. It is
//! one stop for Tab, as [`RowFocus`](crate::RowFocus) makes of a list that
//! draws them all: the arrows, Page Up and Page Down, Home and End go to
//! another row and bring it into view.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Div, FocusHandle, InteractiveElement as _, KeyDownEvent, ListOffset, ListState,
    MouseButton, Stateful, Window,
};

use crate::row_focus::{RowHandle, with_stops};

/// What the keyboard goes to, from the top, each with its row in the list.
/// Several in one row stand beside each other.
pub type Stops<T> = Rc<[(T, usize)]>;

/// Rows a page key moves by before the list was drawn.
const PAGE: usize = 10;

struct Inner<T> {
    /// On the row Tab stops at; it goes along to the next one.
    row: FocusHandle,
    /// Has the keyboard while that row is scrolled out of view and not
    /// drawn, so an arrow still goes on from there.
    rest: FocusHandle,
    stops: RefCell<Stops<T>>,
    /// The stop Tab goes to, and where it was in the list.
    stop: RefCell<Option<T>>,
    at: Cell<usize>,
    list: RefCell<Option<ListState>>,
    /// A key just brought the stop into view, which the list only knows once
    /// it is laid out again.
    brought: Cell<bool>,
}

/// The focus of a virtual list whose rows `T` names.
///
/// Each draw starts with [`Self::begin`], the box around the list is an
/// [`Self::area`], and every thing the keyboard goes to is a [`Self::row`].
pub struct ListFocus<T>(Rc<Inner<T>>);

impl<T> Clone for ListFocus<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> std::fmt::Debug for ListFocus<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListFocus").finish_non_exhaustive()
    }
}

impl<T: Clone + PartialEq + 'static> ListFocus<T> {
    /// No rows yet.
    pub fn new(cx: &App) -> Self {
        Self(Rc::new(Inner {
            row: cx.focus_handle().tab_stop(true),
            rest: cx.focus_handle(),
            stops: RefCell::new(Rc::new([])),
            stop: RefCell::new(None),
            at: Cell::new(0),
            list: RefCell::new(None),
            brought: Cell::new(false),
        }))
    }

    /// Starts a draw of `list` with `stops`. Tab stops at the row the
    /// keyboard was on last while that is in view, else at the first in view.
    pub fn begin(&self, stops: &Stops<T>, list: &ListState, window: &mut Window, cx: &mut App) {
        let i = &*self.0;
        *i.stops.borrow_mut() = Rc::clone(stops);
        *i.list.borrow_mut() = Some(list.clone());
        let in_view = |at: usize| {
            stops.get(at).is_some_and(|(_, row)| {
                list.item_is_above_viewport(*row) != Some(true)
                    && list.item_is_below_viewport(*row) != Some(true)
            })
        };
        let brought = i.brought.take();
        let on_row = i.row.contains_focused(window, cx);
        let resting = i.rest.is_focused(window);
        // The row that left hands over to the one in its place.
        let mut at = self.place(stops).unwrap_or(i.at.get());
        at = at.min(stops.len().saturating_sub(1));
        if on_row && !brought && !in_view(at) {
            window.focus(&i.rest, cx);
        } else if resting && in_view(at) {
            window.focus(&i.row, cx);
        } else if !(on_row || resting || in_view(at)) {
            let top = list.viewport_bounds().top();
            let whole = |row: usize| list.bounds_for_item(row).is_some_and(|b| b.top() >= top);
            at = (stops.iter())
                .position(|(_, row)| whole(*row))
                .unwrap_or(at);
        }
        self.stop_at(stops, at);
    }

    /// Where the stop is among `stops`.
    fn place(&self, stops: &Stops<T>) -> Option<usize> {
        let stop = self.0.stop.borrow();
        let stop = stop.as_ref()?;
        let same = |at: usize| stops.get(at).is_some_and(|(s, _)| s == stop);
        let here = self.0.at.get();
        if same(here) {
            return Some(here);
        }
        stops.iter().position(|(s, _)| s == stop)
    }

    fn stop_at(&self, stops: &Stops<T>, at: usize) {
        self.0.at.set(at);
        *self.0.stop.borrow_mut() = stops.get(at).map(|(s, _)| s.clone());
    }

    /// The box around the list: it hears the keys of the rows.
    pub fn area(&self, el: Stateful<Div>) -> Stateful<Div> {
        let me = self.clone();
        el.track_focus(&self.0.rest)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_key_down(move |ev, window, cx| {
                if me.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            })
    }

    /// `el`, the element whose click the row is, as `stop`. A press of the
    /// mouse leaves the focus where it is.
    pub fn row(&self, stop: &T, el: Stateful<Div>, cx: &App) -> Stateful<Div> {
        if self.is_stop(stop) {
            return RowHandle::of(&self.0.row).on(el, cx);
        }
        el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
    }

    /// Runs `build`, which makes the buttons in the row `stop`: Tab goes to
    /// them from the row it stops at only.
    pub fn parts<R>(&self, stop: &T, build: impl FnOnce() -> R) -> R {
        with_stops(self.is_stop(stop), build)
    }

    fn is_stop(&self, stop: &T) -> bool {
        self.0.stop.borrow().as_ref() == Some(stop)
    }

    /// Whether the list has the keyboard, not something in a row of it.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.0.row.is_focused(window) || self.0.rest.is_focused(window)
    }

    /// Gives the keyboard to the first row.
    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        self.go(0, window, cx);
    }

    /// Goes to another row; returns whether `ev` asked for that.
    fn on_key(&self, ev: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        // An arrow with Alt or Ctrl is a shortcut of the app.
        if ev.keystroke.modifiers.modified() || !self.is_focused(window) {
            return false;
        }
        let stops = Rc::clone(&*self.0.stops.borrow());
        let here = self.0.at.get();
        let to = moved(&ev.keystroke.key, here, &stops, self.page(&stops, here));
        to.is_some_and(|to| self.go(to, window, cx))
    }

    /// How many rows are in view, less the one that stays.
    fn page(&self, stops: &Stops<T>, here: usize) -> usize {
        let list = self.0.list.borrow();
        let height = list.as_ref().zip(stops.get(here)).and_then(|(list, stop)| {
            let row = list.bounds_for_item(stop.1)?.size.height;
            Some(f32::from(list.viewport_bounds().size.height) / f32::from(row).max(1.))
        });
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive number"
        )]
        height.map_or(PAGE, |rows| (rows as usize).saturating_sub(1).max(1))
    }

    fn go(&self, to: usize, window: &mut Window, cx: &mut App) -> bool {
        let stops = Rc::clone(&*self.0.stops.borrow());
        let Some((_, row)) = stops.get(to) else {
            return false;
        };
        self.stop_at(&stops, to);
        if let Some(list) = &*self.0.list.borrow() {
            if to == 0 {
                // With the heading above it.
                list.scroll_to(ListOffset::default());
            } else if to + 1 == stops.len() {
                // With what stands under it.
                list.scroll_to(ListOffset {
                    item_ix: list.item_count(),
                    offset_in_item: gpui::px(0.),
                });
            } else if list.bounds_for_item(*row).is_some() {
                list.scroll_to_reveal_item(*row);
            } else {
                // Above the view, or with rows between that have no height
                // yet: at the top, or as near to it as the list goes.
                list.scroll_to(ListOffset {
                    item_ix: *row,
                    offset_in_item: gpui::px(0.),
                });
            }
        }
        self.0.brought.set(true);
        window.focus(&self.0.row, cx);
        window.refresh();
        true
    }
}

/// The stop `key` goes to from the one at `here`, with `page` rows to a page.
fn moved<T>(key: &str, here: usize, stops: &[(T, usize)], page: usize) -> Option<usize> {
    let last = stops.len().checked_sub(1)?;
    let here = here.min(last);
    let row = stops.get(here)?.1;
    let first_from = |row: usize| stops.partition_point(|s| s.1 < row);
    let column = here - first_from(row);
    // The stop below or above `here` in the row of the stop `at`.
    let beside = |at: usize| {
        let row = stops.get(at).map_or(row, |s| s.1);
        (first_from(row) + column).min(first_from(row + 1).saturating_sub(1))
    };
    let next = first_from(row + 1);
    Some(match key {
        "home" => 0,
        "end" => last,
        "up" => (here - column).checked_sub(1).map_or(here, beside),
        "down" if next > last => here,
        "down" => beside(next),
        "pageup" => beside(first_from(row.saturating_sub(page))),
        "pagedown" => beside(first_from(row + page).min(last)),
        "left" if column > 0 => here - 1,
        "right" if here + 1 < next => here + 1,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::moved;

    /// Two headings and rows of two, the last of a half shorter.
    #[test]
    fn the_keys_stay_in_their_column_and_inside_the_list() {
        // Row 0 is a heading, and so is row 3.
        let rows = [1, 1, 2, 4, 4, 5, 5];
        let stops: Vec<((), usize)> = rows.map(|row| ((), row)).to_vec();
        let to = |key, here| moved(key, here, &stops, 3);
        assert_eq!([to("down", 0), to("down", 1)], [Some(2), Some(2)]);
        assert_eq!([to("down", 3), to("down", 4)], [Some(5), Some(6)]);
        assert_eq!([to("down", 6), to("up", 0)], [Some(6), Some(0)]);
        assert_eq!([to("up", 2), to("up", 6)], [Some(0), Some(4)]);
        assert_eq!([to("left", 1), to("right", 0)], [Some(0), Some(1)]);
        assert_eq!([to("left", 3), to("right", 2)], [None, None]);
        assert_eq!([to("pagedown", 1), to("pagedown", 5)], [Some(4), Some(5)]);
        assert_eq!([to("pageup", 6), to("pageup", 1)], [Some(2), Some(1)]);
        assert_eq!([to("home", 4), to("end", 0)], [Some(0), Some(6)]);
        assert_eq!(to("a", 0), None);
        assert_eq!(moved::<()>("down", 0, &[], 3), None);
        assert_eq!(moved("up", 40, &stops, 3), Some(4), "rows went away");
    }
}
