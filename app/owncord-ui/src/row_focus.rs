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
    App, Bounds, BoxShadow, Div, ElementId, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, ListState, MouseButton, ParentElement as _, Pixels, Point,
    ScrollHandle, Stateful, Styled as _, Window, canvas, div, point, px,
};

use crate::virtual_rows::bring_edge;
use crate::{Button, Theme};

/// The width of the ring, which lies inside the row: a list clips its rows.
const RING: f32 = 2.;

/// How often a list scrolls to a row that Tab came to: rows on the way that
/// turn out higher push it out again, and a list may have no room for any.
const TRIES: u8 = 3;

/// The ring around what has the keyboard, inside its bounds.
pub fn focus_ring(cx: &App) -> Vec<BoxShadow> {
    focus_ring_in(Theme::of(cx).colors.focus_ring)
}

/// That ring in `color`, for what is filled with the accent: in some themes
/// the ring's own colour is the accent.
pub fn focus_ring_in(color: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(RING),
        inset: true,
    }]
}

thread_local! {
    /// Whether Tab stops at what is built now ([`with_stops`]).
    static STOPS: Cell<bool> = const { Cell::new(true) };
}

/// Runs `build`. Tab stops at the buttons and [`pressable`]s made in it only
/// if `on`: a long list keeps one stop, and the parts of its picked row are
/// the only others.
pub fn with_stops<R>(on: bool, build: impl FnOnce() -> R) -> R {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            STOPS.set(self.0);
        }
    }
    let _before = Before(STOPS.replace(on));
    build()
}

/// Whether Tab stops at what is built now. A component that is drawn later
/// than it is made asks for this when it is made.
pub(crate) fn stops() -> bool {
    STOPS.get()
}

/// Makes `el` a stop for Tab that Enter and Space click, unless
/// [`with_stops`] says no. A press of the mouse leaves the focus where it
/// is, as a press of a button does.
pub fn pressable(el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    pressable_if(stops(), el, cx)
}

/// A [`pressable`] filled with a strong colour, whose ring is `ring`: the
/// colour of its text, as on the kit's buttons.
pub fn pressable_on(el: Stateful<Div>, ring: Hsla) -> Stateful<Div> {
    pressable_with(stops(), el, focus_ring_in(ring))
}

/// A [`pressable`] that Tab stops at only if `stop`.
pub(crate) fn pressable_if(stop: bool, el: Stateful<Div>, cx: &App) -> Stateful<Div> {
    pressable_with(stop, el, focus_ring(cx))
}

fn pressable_with(stop: bool, el: Stateful<Div>, ring: Vec<BoxShadow>) -> Stateful<Div> {
    let el = el.on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
    if !stop {
        return el;
    }
    // In a list Tab brings it into view.
    gpui_kit::base::revealed(el.tab_index(0).focus_visible(move |s| s.shadow(ring)))
}

/// Which arrows go to another row.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Arrows {
    /// Up and Down.
    #[default]
    Down,
    /// Left and Right.
    Across,
    /// All four, each to the nearest one on its side.
    Around,
}

/// The focus of one row of a [`RowFocus`].
#[derive(Clone)]
pub struct RowHandle {
    focus: FocusHandle,
    /// What a press of the mouse on the row gives the focus to.
    home: Option<FocusHandle>,
    at: Rc<Spot>,
}

/// Where a row was drawn last.
#[derive(Default)]
struct Spot {
    bounds: Cell<Bounds<Pixels>>,
    /// Drawn since the last draw began: a virtual list leaves rows out.
    drawn: Cell<bool>,
    /// The list has to scroll until the whole row shows.
    wanted: Cell<bool>,
    /// How often it scrolled there since the keyboard came to the row.
    tries: Cell<u8>,
}

impl Spot {
    fn drawn_at(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        self.bounds.set(bounds);
        self.drawn.set(true);
        self.tries.set(0);
        if self.wanted.take() {
            window.request_autoscroll(bounds);
        }
    }
}

impl RowHandle {
    /// A row with the focus `focus`.
    pub(crate) fn of(focus: &FocusHandle) -> Self {
        Self {
            focus: focus.clone(),
            home: None,
            at: Rc::default(),
        }
    }

    /// Where a menu of the row opens from the keyboard: under its left end.
    pub(crate) fn menu_point(&self) -> impl Fn() -> Point<Pixels> + use<> {
        let at = self.at.clone();
        move || at.bounds.get().bottom_left()
    }

    /// A press of the mouse gives the focus to `home` instead.
    #[must_use]
    pub fn home(mut self, home: &FocusHandle) -> Self {
        self.home = Some(home.clone());
        self
    }

    /// Gives the focus to `button`, which is the row.
    #[must_use]
    pub fn on_button(&self, button: Button) -> Button {
        button.track_focus(&self.focus)
    }

    /// Gives the focus to `el`, the element whose click the row is.
    pub fn on(self, el: Stateful<Div>, cx: &App) -> Stateful<Div> {
        let ring = focus_ring(cx);
        self.framed(el).focus_visible(move |s| s.shadow(ring))
    }

    /// The same for what fills `el`, which would cover the ring: the caller
    /// colours its border.
    pub fn framed(self, el: Stateful<Div>) -> Stateful<Div> {
        let (home, at) = (self.home, self.at);
        el.relative()
            .track_focus(&self.focus)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                // A button in the row leaves the focus where it is.
                if let Some(home) = home.as_ref().filter(|_| !window.default_prevented()) {
                    window.focus(home, cx);
                }
                window.prevent_default();
            })
            .child(
                canvas(
                    move |bounds, window, _| at.drawn_at(bounds, window),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
    }
}

struct Row {
    id: ElementId,
    /// The row of the virtual list it is in.
    item: Option<usize>,
    handle: RowHandle,
}

/// The rows of a list as one stop for Tab, on the row the keyboard was on
/// last. The arrows, Home and End go to another row.
///
/// Each draw starts with [`Self::begin`], asks for every row from the top
/// with [`Self::row`] and ends with [`Self::end`]; the list's scroll area
/// tracks [`Self::scroll`] and calls [`Self::on_key`].
///
/// In a virtual list a draw starts with [`Self::begin_in`] and names every
/// row with [`Self::row_in`], drawn or not; those drawn get theirs with
/// [`Self::drawn_row`]. [`Self::entry`] stands after the list.
#[derive(Default)]
pub struct RowFocus {
    home: Option<FocusHandle>,
    arrows: Arrows,
    scroll: ScrollHandle,
    rows: RefCell<Vec<Row>>,
    /// The rows of the draw before.
    before: RefCell<HashMap<ElementId, RowHandle>>,
    stop: RefCell<Option<ElementId>>,
    /// The active row of the last draw.
    active: RefCell<Option<ElementId>>,
    /// The virtual list the rows are in.
    list: RefCell<Option<ListState>>,
    /// The row in it where Tab stops since the last draw.
    stops_at: RefCell<Option<(usize, RowHandle)>>,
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
            arrows: Arrows::Across,
            ..Self::default()
        }
    }

    /// Tiles beside and above each other in what `home` is the focus of: an
    /// arrow goes to the nearest one on its side.
    pub fn around(home: FocusHandle) -> Self {
        Self {
            arrows: Arrows::Around,
            ..Self::within(home)
        }
    }

    /// What the scroll area of the list tracks.
    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Starts a draw.
    pub fn begin(&self) {
        self.list.take();
        let rows = self.rows.take();
        *self.before.borrow_mut() = rows.into_iter().map(|r| (r.id, r.handle)).collect();
    }

    /// Starts a draw of rows in `list`.
    pub fn begin_in(&self, list: ListState) {
        self.begin();
        *self.list.borrow_mut() = Some(list);
    }

    /// The focus of the next row, which `id` names among them.
    pub fn row(&self, id: impl Into<ElementId>, cx: &App) -> RowHandle {
        self.add(id.into(), None, cx)
    }

    /// Names the next row, which is in row `item` of the virtual list.
    pub fn row_in(&self, item: usize, id: impl Into<ElementId>, cx: &App) {
        self.add(id.into(), Some(item), cx);
    }

    fn add(&self, id: ElementId, item: Option<usize>, cx: &App) -> RowHandle {
        let known = self.before.borrow_mut().remove(&id);
        let handle = known.unwrap_or_else(|| self.new_handle(cx));
        handle.at.drawn.set(false);
        self.rows.borrow_mut().push(Row {
            id,
            item,
            handle: handle.clone(),
        });
        handle
    }

    fn new_handle(&self, cx: &App) -> RowHandle {
        RowHandle {
            focus: cx.focus_handle(),
            home: self.home.clone(),
            at: Rc::default(),
        }
    }

    /// The focus of a row that [`Self::row_in`] named.
    pub fn drawn_row(&self, item: usize, id: impl Into<ElementId>, cx: &App) -> RowHandle {
        let (id, item) = (id.into(), Some(item));
        let rows = self.rows.borrow();
        let from = rows.partition_point(|r| r.item < item);
        let of_item = rows.iter().skip(from).take_while(|r| r.item == item);
        let row = of_item.into_iter().find(|r| r.id == id);
        row.map_or_else(|| self.new_handle(cx), |r| r.handle.clone())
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
        self.stops_at.take();
        for row in &*rows {
            let is_stop = Some(&row.id) == stop.as_ref();
            let _ = row.handle.focus.clone().tab_stop(is_stop);
            if let Some(item) = row.item.filter(|_| is_stop) {
                *self.stops_at.borrow_mut() = Some((item, row.handle.clone()));
            }
        }
    }

    /// Stands after a virtual list: where Tab stops while the row it stops
    /// at is out of view. The list scrolls there once Tab came.
    pub fn entry(&self) -> impl gpui::IntoElement + use<> {
        let stop = self.stops_at.borrow().clone();
        let list = self.list.borrow().clone();
        canvas(
            move |bounds, window, cx| {
                let (item, stop) = stop.filter(|(_, s)| !s.at.drawn.get())?;
                let tries = stop.at.tries.get();
                if !stop.focus.is_focused(window) {
                    stop.at.tries.set(0);
                } else if let Some(list) = list.filter(|_| tries < TRIES) {
                    stop.at.tries.set(tries + 1);
                    bring_edge(&list, item);
                    stop.at.wanted.set(true);
                    window.defer(cx, |window, _| window.refresh());
                }
                let mut el = div().track_focus(&stop.focus).into_any_element();
                el.prepaint_as_root(bounds.origin, bounds.size.map(Into::into), window, cx);
                Some(el)
            },
            |_, el, window, cx| {
                if let Some(mut el) = el {
                    el.paint(window, cx);
                }
            },
        )
        .absolute()
        .size_0()
    }

    /// Whether the keyboard is on one of the rows.
    pub fn is_focused(&self, window: &Window) -> bool {
        let rows = self.rows.borrow();
        rows.iter().any(|r| r.handle.focus.is_focused(window))
    }

    /// The row that has the keyboard, or has it on something in it.
    pub fn holder(&self, window: &Window, cx: &App) -> Option<ElementId> {
        let rows = self.rows.borrow();
        rows.iter()
            .find(|r| r.handle.focus.contains_focused(window, cx))
            .map(|r| r.id.clone())
    }

    /// Whether the keyboard is on the row `id` itself.
    pub fn is_on(&self, id: &ElementId, window: &Window) -> bool {
        let rows = self.rows.borrow();
        rows.iter()
            .any(|r| r.id == *id && r.handle.focus.is_focused(window))
    }

    /// The nearest row on the side of `here` that `key` points to.
    fn beside(rows: &[Row], here: usize, key: &str) -> Option<usize> {
        let from = rows.get(here)?.handle.at.bounds.get().center();
        let far = |row: &Row| {
            let by = row.handle.at.bounds.get().center() - from;
            let (x, y) = (f32::from(by.x), f32::from(by.y));
            let (along, aside) = match key {
                "left" => (-x, y),
                "right" => (x, y),
                "up" => (-y, x),
                _ => (y, x),
            };
            // One straight ahead goes before a nearer one that is aside.
            (along >= 1.).then_some(along + 2. * aside.abs())
        };
        (rows.iter().enumerate())
            .filter_map(|(at, row)| Some((at, far(row)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(at, _)| at)
    }

    /// Gives the keyboard to the row Tab stops at, of rows that are drawn.
    pub fn enter(&self, window: &mut Window, cx: &mut App) {
        let rows = self.rows.borrow();
        let stop = self.stop.borrow().clone().or(self.active.borrow().clone());
        let row = (rows.iter().find(|r| Some(&r.id) == stop.as_ref())).or(rows.first());
        if let Some(row) = row {
            window.focus(&row.handle.focus, cx);
        }
    }

    /// The row the keyboard is on.
    pub fn focused(&self, window: &Window) -> Option<ElementId> {
        let rows = self.rows.borrow();
        (rows.iter().find(|r| r.handle.focus.is_focused(window))).map(|r| r.id.clone())
    }

    /// Puts the keyboard on the row `id`; returns whether the last draw had
    /// it.
    pub fn focus(&self, id: &ElementId, window: &mut Window, cx: &mut App) -> bool {
        let rows = self.rows.borrow();
        let Some(next) = rows.iter().find(|r| r.id == *id) else {
            return false;
        };
        for row in &*rows {
            let _ = (row.handle.focus.clone()).tab_stop(row.id == next.id);
        }
        *self.stop.borrow_mut() = Some(next.id.clone());
        window.focus(&next.handle.focus, cx);
        match (&*self.list.borrow(), next.item) {
            (Some(list), Some(item)) => {
                bring_edge(list, item);
                next.handle.at.wanted.set(true);
            }
            _ => self.reveal(next.handle.at.bounds.get()),
        }
        true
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
        let to = match (ev.keystroke.key.as_str(), self.arrows) {
            ("home", _) => 0,
            ("end", _) => last,
            (key @ ("left" | "right" | "up" | "down"), Arrows::Around) => {
                Self::beside(&rows, here, key).unwrap_or(here)
            }
            ("up", Arrows::Down) | ("left", Arrows::Across) => here.saturating_sub(1),
            ("down", Arrows::Down) | ("right", Arrows::Across) => (here + 1).min(last),
            _ => return false,
        };
        let next = rows.get(to).map(|r| r.id.clone());
        drop(rows);
        next.is_some_and(|id| self.focus(&id, window, cx))
    }

    /// Scrolls just far enough to show what is at `row`.
    fn reveal(&self, row: Bounds<Pixels>) {
        let (view, mut offset) = (self.scroll.bounds(), self.scroll.offset());
        if row.top() < view.top() {
            offset.y += view.top() - row.top();
        } else if row.bottom() > view.bottom() {
            offset.y -= row.bottom() - view.bottom();
        }
        if self.arrows == Arrows::Around {
            if row.left() < view.left() {
                offset.x += view.left() - row.left();
            } else if row.right() > view.right() {
                offset.x -= row.right() - view.right();
            }
        }
        self.scroll.set_offset(offset);
    }
}
