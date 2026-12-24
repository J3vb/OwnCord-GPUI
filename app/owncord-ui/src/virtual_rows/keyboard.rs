//! The keyboard in a virtual list. Only the rows in view are drawn, and Tab
//! finds only what is drawn: the row with the keyboard stays drawn when the
//! wheel takes it out of view, and brings the edges of its neighbours along.

use std::hash::Hash;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, FocusHandle, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, List, ListOffset, ListState, Pixels, Window, list, px,
};

use super::VirtualRows;

/// How much of a row counts as in view: enough to be drawn.
const EDGE: Pixels = px(1.);

impl<K: Eq + Hash> VirtualRows<K> {
    /// As [`Self::sync`], for rows with something the keyboard goes to. They
    /// are drawn through [`Self::element`].
    pub fn sync_focusable(&self, keys: Vec<K>, cx: &App) {
        self.splice(keys, Some(&|| cx.focus_handle()));
    }

    /// Row `ix` has another height than when it was last in view.
    pub fn resized(&self, ix: usize) {
        self.list.remeasure_items(ix..ix.saturating_add(1));
    }

    /// The list, which asks `build` for the rows in view.
    pub fn element(
        &self,
        build: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> List {
        // Not sooner: a guess hides where the rows in view are until they are
        // laid out again.
        self.guess_heights();
        let focus = self.focus.borrow().clone();
        list(self.list(), move |ix, window, cx| {
            let row = build(ix, window, cx);
            match focus.get(ix) {
                Some(focus) => Holder {
                    focus: focus.clone(),
                    row,
                }
                .into_any_element(),
                None => row,
            }
        })
    }

    /// For rows with buttons of their own, which Tab goes through: a row the
    /// keyboard came to is scrolled into view with the edges of both rows
    /// beside it. Called at each draw, before [`Self::element`].
    pub fn follow_keyboard(&self, window: &Window, cx: &App) {
        let focus = self.focus.borrow();
        let ix = focus.iter().position(|f| f.contains_focused(window, cx));
        let now = ix.and_then(|ix| focus.get(ix)).cloned();
        let came = *self.on.borrow() != now;
        *self.on.borrow_mut() = now;
        let row = ix.filter(|_| came && window.last_input_was_keyboard());
        let Some(row) = row.and_then(|ix| self.list.bounds_for_item(ix)) else {
            return;
        };
        let view = self.list.viewport_bounds();
        let above = row.top() - EDGE - view.top();
        let below = row.bottom() + EDGE - view.bottom();
        if above < px(0.) {
            self.list.scroll_by(above);
        } else if below > px(0.) {
            // A row higher than the view keeps its top in it.
            self.list.scroll_by(below.min(above));
        }
    }
}

/// Scrolls `list` until an edge of row `ix` shows, when none of it does. The
/// row is drawn then, and asks for the part of it that is wanted.
pub(crate) fn bring_edge(list: &ListState, ix: usize) {
    let top = list.logical_scroll_top();
    let at_top = ListOffset {
        item_ix: ix,
        offset_in_item: px(0.),
    };
    if ix < top.item_ix {
        list.scroll_to(ListOffset {
            item_ix: ix + 1,
            offset_in_item: px(0.),
        });
        list.scroll_by(-EDGE);
        // Not measured yet: its height is unknown.
        if list.logical_scroll_top().item_ix != ix {
            list.scroll_to(at_top);
        }
        return;
    }
    match list.bounds_for_item(ix) {
        Some(row) => {
            let hidden = row.top() - list.viewport_bounds().bottom();
            if hidden >= px(0.) {
                list.scroll_by(hidden + EDGE);
            }
        }
        None => list.scroll_to(at_top),
    }
}

/// A row and what holds the keyboard's place in it. Not a `div` that tracks
/// the focus: a press of the mouse would give that one the keyboard.
struct Holder {
    focus: FocusHandle,
    row: AnyElement,
}

impl Element for Holder {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.row.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_focus_handle(&self.focus, cx);
        self.row.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.paint(window, cx);
    }
}
