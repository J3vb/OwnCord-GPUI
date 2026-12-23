//! The keyboard on things that are not buttons of the kit: rows of a list
//! ([`RowFocus`]) and single ones ([`pressable`]). Enter and Space click what
//! has the focus, Shift+F10 opens its menu, and the ring shows only once the
//! keyboard is used.
//!
//! The rows are one stop for Tab, as `enableRovingNavigation` in J3vb/OwnCord
//! (AGPL-3.0) `Client/src/lib/ui/a11y.ts` does it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, Bounds, BoxShadow, Div, ElementId, FocusHandle, InteractiveElement as _, KeyDownEvent,
    MouseButton, ParentElement as _, Pixels, Point, ScrollHandle, Stateful, Styled as _, Window,
    canvas, point, px,
};

use crate::Theme;

/// The width of the ring, which lies inside the row: a list clips its rows.
const RING: f32 = 2.;

/// The ring around what has the keyboard, inside its bounds.
pub fn focus_ring(cx: &App) -> Vec<BoxShadow> {
    let color = Theme::of(cx).colors.focus_ring;
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(RING),
        inset: true,
    }]
}

/// Makes `el` a stop for Tab that Enter and Space click. A press of the
/// mouse leaves the focus where it is, as a press of a button does.
pub fn pressable(el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let ring = focus_ring(cx);
    el.tab_index(0)
        .focus_visible(move |s| s.shadow(ring))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// The focus of one row of a [`RowFocus`].
#[derive(Clone)]
pub struct RowHandle {
    focus: FocusHandle,
    /// What a press of the mouse on the row gives the focus to.
    home: Option<FocusHandle>,
    /// Where the row was drawn last.
    at: Rc<Cell<Bounds<Pixels>>>,
}

impl RowHandle {
    /// Where a menu of the row opens from the keyboard: under its left end.
    pub(crate) fn menu_point(&self) -> impl Fn() -> Point<Pixels> + use<> {
        let at = self.at.clone();
        move || at.get().bottom_left()
    }

    /// Gives the focus to `el`, the element whose click the row is.
    pub fn on(self, el: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let (ring, home, at) = (focus_ring(cx), self.home, self.at);
        el.relative()
            .track_focus(&self.focus)
            .focus_visible(move |s| s.shadow(ring))
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                if let Some(home) = &home {
                    window.focus(home, cx);
                }
                window.prevent_default();
            })
            .child(
                canvas(move |bounds, _, _| at.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
    }
}

struct Row {
    id: ElementId,
    handle: RowHandle,
}

/// The rows of a list as one stop for Tab, on the row the keyboard was on
/// last. Up, Down, Home and End go to another row.
///
/// Each draw starts with [`Self::begin`], asks for every row from the top
/// with [`Self::row`] and ends with [`Self::end`]; the list's scroll area
/// tracks [`Self::scroll`] and calls [`Self::on_key`].
#[derive(Default)]
pub struct RowFocus {
    home: Option<FocusHandle>,
    across: bool,
    scroll: ScrollHandle,
    rows: RefCell<Vec<Row>>,
    /// The rows of the draw before.
    before: RefCell<HashMap<ElementId, RowHandle>>,
    stop: RefCell<Option<ElementId>>,
    /// The active row of the last draw.
    active: RefCell<Option<ElementId>>,
}

impl RowFocus {
    /// Rows in what `home` is the focus of: a press of the mouse on a row
    /// gives it the focus. By default the focus stays where it is.
    pub fn within(home: FocusHandle) -> Self {
        Self {
            home: Some(home),
            ..Self::default()
        }
    }

    /// Rows beside each other: Left and Right instead of Up and Down.
    pub fn across() -> Self {
        Self {
            across: true,
            ..Self::default()
        }
    }

    /// What the scroll area of the list tracks.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Starts a draw.
    pub fn begin(&self) {
        let rows = self.rows.take();
        *self.before.borrow_mut() = rows.into_iter().map(|r| (r.id, r.handle)).collect();
    }

    /// The focus of the next row, which `id` names among them.
    pub fn row(&self, id: impl Into<ElementId>, cx: &App) -> RowHandle {
        let id = id.into();
        let known = self.before.borrow_mut().remove(&id);
        let handle = known.unwrap_or_else(|| RowHandle {
            focus: cx.focus_handle(),
            home: self.home.clone(),
            at: Rc::default(),
        });
        self.rows.borrow_mut().push(Row {
            id,
            handle: handle.clone(),
        });
        handle
    }

    /// Ends a draw. Tab stops at `active` once that is another row, then
    /// at the row the keyboard was on last, else at the first.
    pub fn end(&self, active: Option<&ElementId>) {
        self.before.take();
        if self.active.borrow().as_ref() != active {
            *self.active.borrow_mut() = active.cloned();
            self.stop.take();
        }
        let rows = self.rows.borrow();
        let has = |id: &ElementId| rows.iter().any(|r| r.id == *id);
        let stop = (self.stop.borrow().clone().filter(&has))
            .or_else(|| active.cloned().filter(&has))
            .or_else(|| rows.first().map(|r| r.id.clone()));
        for row in &*rows {
            let _ = (row.handle.focus.clone()).tab_stop(Some(&row.id) == stop.as_ref());
        }
    }

    /// Whether the keyboard is on one of the rows.
    pub fn is_focused(&self, window: &Window) -> bool {
        let rows = self.rows.borrow();
        rows.iter().any(|r| r.handle.focus.is_focused(window))
    }

    /// Goes to another row; returns whether `ev` asked for that.
    pub fn on_key(&self, ev: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        // An arrow with Alt or Ctrl is a shortcut of the app.
        if ev.keystroke.modifiers.modified() {
            return false;
        }
        let rows = self.rows.borrow();
        let here = rows.iter().position(|r| r.handle.focus.is_focused(window));
        let Some(here) = here else {
            return false;
        };
        let last = rows.len().saturating_sub(1);
        let (back, on) = if self.across {
            ("left", "right")
        } else {
            ("up", "down")
        };
        let to = match ev.keystroke.key.as_str() {
            key if key == back => here.saturating_sub(1),
            key if key == on => (here + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let Some(next) = rows.get(to) else {
            return false;
        };
        for row in &*rows {
            let _ = (row.handle.focus.clone()).tab_stop(row.id == next.id);
        }
        *self.stop.borrow_mut() = Some(next.id.clone());
        window.focus(&next.handle.focus, cx);
        self.reveal(next.handle.at.get());
        true
    }

    /// Scrolls just far enough to show what is at `row`.
    fn reveal(&self, row: Bounds<Pixels>) {
        let (view, mut offset) = (self.scroll.bounds(), self.scroll.offset());
        if row.top() < view.top() {
            offset.y += view.top() - row.top();
        } else if row.bottom() > view.bottom() {
            offset.y -= row.bottom() - view.bottom();
        }
        self.scroll.set_offset(offset);
    }
}
