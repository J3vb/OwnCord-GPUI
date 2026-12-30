//! Text the mouse can select and Ctrl+C copies (D-279).
//!
//! The window's selection itself is gpui-base's (`TextSelection`): it runs
//! the drag, double and triple clicks, scrolling at the edges and copying
//! from the kit's `Root`. Its own element, `SelectableText`, draws plain
//! highlights only, so this one adds a text drawn elsewhere (styled runs,
//! clickable ranges) to that selection.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};

use gpui::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, Global, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, SharedString,
    Subscription, TextLayout, Window, WindowId, fill, point,
};
use gpui_kit::base::{
    TextSelection, TextSelectionEvent, TextSelectionHandle, TextSelectionRegistration,
    TextSelectionRun,
};

/// Whether the press that ends now selected text, so it is no click on the
/// link under it. One character may be a hand that shook.
pub(crate) fn ends_a_selection(window: &mut Window, cx: &mut App) -> bool {
    TextSelection::selected_text(window, cx)
        .chars()
        .nth(1)
        .is_some()
}

/// The drawn texts and whether the selection covers part of each. A text
/// that is no longer drawn leaves by itself: its element holds the cell.
#[derive(Default)]
struct Drawn(Vec<(WindowId, u64, Weak<Cell<bool>>)>);

impl Global for Drawn {}

/// The selected text, when all of it is in the texts whose place is in
/// `orders`.
pub(crate) fn selected_in(
    orders: &Range<u64>,
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let here = window.window_handle().window_id();
    let (mut inside, mut outside) = (false, false);
    for (id, order, covered) in &cx.try_global::<Drawn>()?.0 {
        if *id == here && covered.upgrade().is_some_and(|c| c.get()) {
            if orders.contains(order) {
                inside = true;
            } else {
                outside = true;
            }
        }
    }
    if !inside || outside {
        return None;
    }
    Some(TextSelection::selected_text(window, cx)).filter(|t| !t.is_empty())
}

/// A drawn text that takes part in the window's selection.
pub(crate) struct Selectable {
    id: ElementId,
    /// Its place among the window's texts: selected parts are copied in
    /// this order, one per line.
    order: u64,
    text: SharedString,
    layout: TextLayout,
    color: Hsla,
    copied: Vec<(Range<usize>, SharedString)>,
    child: AnyElement,
}

impl Selectable {
    /// `child` draws `text` with `layout` and nothing else.
    pub(crate) fn new(
        id: impl Into<ElementId>,
        order: u64,
        text: impl Into<SharedString>,
        layout: TextLayout,
        color: Hsla,
        child: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            order,
            text: text.into(),
            layout,
            color,
            copied: Vec::new(),
            child: child.into_any_element(),
        }
    }

    /// Parts that copy as another text than is drawn (a picture's place), in
    /// order.
    pub(crate) fn copied_as(mut self, parts: Vec<(Range<usize>, SharedString)>) -> Self {
        self.copied = parts;
        self
    }
}

/// `text[range]` with each of `parts` in it, whole or not, replaced.
fn copy_text(text: &str, range: &Range<usize>, parts: &[(Range<usize>, SharedString)]) -> String {
    let mut out = String::new();
    let mut at = range.start;
    for (part, copied) in parts {
        if part.start >= range.end || part.end <= at {
            continue;
        }
        out.push_str(text.get(at..part.start.max(at)).unwrap_or_default());
        out.push_str(copied);
        at = part.end;
    }
    out.push_str(text.get(at..range.end).unwrap_or_default());
    out
}

/// What the painted selection copies, in a text with parts that copy as
/// something else.
type Copied = Rc<RefCell<String>>;

/// What a text keeps between frames.
struct Kept {
    handle: TextSelectionHandle,
    copy: Copied,
    covered: Rc<Cell<bool>>,
    text: SharedString,
    _drawn: Subscription,
}

/// Draws the text again when the selection in it changed, which a drag does
/// without a frame of its own. Only the view it stands in: a refresh of the
/// window draws every cached view too.
fn draw_changes(handle: &TextSelectionHandle, window: &Window, cx: &mut App) -> Subscription {
    let view = window.current_view();
    let on = move |event: &TextSelectionEvent, cx: &mut App| {
        if matches!(event, TextSelectionEvent::SelectionChanged(_)) {
            cx.notify(view);
        }
    };
    handle.subscribe(on, cx)
}

impl Element for Selectable {
    type RequestLayoutState = (TextSelectionHandle, Copied, Rc<Cell<bool>>);
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let new = |window: &mut Window, cx: &mut App| {
            let handle = TextSelectionHandle::new(self.text.clone(), cx);
            let copy = Copied::default();
            if !self.copied.is_empty() {
                let copy = Rc::clone(&copy);
                handle.copy_with(move |_| copy.borrow().clone(), cx);
            }
            let covered = Rc::new(Cell::new(false));
            let here = window.window_handle().window_id();
            let drawn = &mut cx.default_global::<Drawn>().0;
            drawn.retain(|(_, _, c)| c.strong_count() > 0);
            drawn.push((here, self.order, Rc::downgrade(&covered)));
            Kept {
                covered,
                _drawn: draw_changes(&handle, window, cx),
                text: self.text.clone(),
                handle,
                copy,
            }
        };
        let state = match global_id {
            Some(id) => window.with_element_state(id, |kept: Option<Kept>, window| {
                // Another text (an edit) starts without a selection: the old
                // ends mean nothing in it.
                let kept = kept
                    .filter(|k| k.text == self.text)
                    .unwrap_or_else(|| new(window, cx));
                let state = (
                    kept.handle.clone(),
                    Rc::clone(&kept.copy),
                    Rc::clone(&kept.covered),
                );
                (state, kept)
            }),
            None => {
                let kept = new(window, cx);
                (kept.handle, kept.copy, kept.covered)
            }
        };
        (self.child.request_layout(window, cx), state)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, _, _): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        // Below the text's own hitbox, which knows its links.
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(handle, window, cx);
        handle.register(registration, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (handle, copy, covered): &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Before the text, whose links ask for the hand.
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        self.child.paint(window, cx);
        let run = TextSelectionRun::new(self.text.clone(), self.layout.clone(), bounds);
        let projection = handle.update_runs(&[run], cx);
        covered.set((projection.ranges().iter().flatten()).any(|range| !range.is_empty()));
        if !self.copied.is_empty() {
            *copy.borrow_mut() = projection
                .ranges()
                .iter()
                .flatten()
                .map(|range| copy_text(&self.text, range, &self.copied))
                .collect();
        }
        for range in projection.ranges().iter().flatten() {
            let ends = (
                self.layout.position_for_index(range.start),
                self.layout.position_for_index(range.end),
            );
            if let (Some(start), Some(end)) = ends {
                for quad in quads(start, end, self.layout.bounds(), self.layout.line_height()) {
                    // Over the text, as inline code has an opaque ground.
                    window.paint_quad(fill(quad, self.color));
                }
            }
        }
    }
}

/// The lines between two places in a text of `bounds`.
pub(crate) fn quads(
    start: gpui::Point<Pixels>,
    end: gpui::Point<Pixels>,
    bounds: Bounds<Pixels>,
    line: Pixels,
) -> Vec<Bounds<Pixels>> {
    if start.y == end.y {
        return vec![Bounds::from_corners(start, point(end.x, end.y + line))];
    }
    let mut out = vec![Bounds::from_corners(
        start,
        point(bounds.right(), start.y + line),
    )];
    if end.y > start.y + line {
        out.push(Bounds::from_corners(
            point(bounds.left(), start.y + line),
            point(bounds.right(), end.y),
        ));
    }
    out.push(Bounds::from_corners(
        point(bounds.left(), end.y),
        point(end.x, end.y + line),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_copies_as_the_text_typed_for_it() {
        // Two pictures, drawn as "__".
        let text = "a __ b __";
        let parts = [(2..4, ":x:".into()), (7..9, ":y:".into())];
        let copy = |range| copy_text(text, &range, &parts);
        assert_eq!(copy(0..9), "a :x: b :y:");
        assert_eq!(copy(3..6), ":x: b", "half a picture is the picture");
        assert_eq!(copy(4..7), " b ");
        assert_eq!(copy(0..1), "a");
    }
}
