//! Text the mouse can select and Ctrl+C copies (D-279).
//!
//! The window's selection itself is gpui-base's (`TextSelection`): it runs
//! the drag, double and triple clicks, scrolling at the edges and copying
//! from the kit's `Root`. Its own element, `SelectableText`, draws plain
//! highlights only, so this one adds a text drawn elsewhere (styled runs,
//! clickable ranges) to that selection.

use gpui::{
    AnyElement, App, Bounds, CursorStyle, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, SharedString,
    Subscription, TextLayout, Window, fill, point,
};
use gpui_kit::base::{
    TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
};

/// Whether the press that ends now selected text, so it is no click on the
/// link under it. One character may be a hand that shook.
pub(crate) fn ends_a_selection(window: &mut Window, cx: &mut App) -> bool {
    TextSelection::selected_text(window, cx)
        .chars()
        .nth(1)
        .is_some()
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
            child: child.into_any_element(),
        }
    }
}

/// What a text keeps between frames.
struct Kept {
    handle: TextSelectionHandle,
    text: SharedString,
    /// A drag changes the selection without a frame of its own.
    _refresh: Subscription,
}

impl Element for Selectable {
    type RequestLayoutState = TextSelectionHandle;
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
            Kept {
                _refresh: handle.refresh_window_on_change(window, cx),
                text: self.text.clone(),
                handle,
            }
        };
        let handle = match global_id {
            Some(id) => window.with_element_state(id, |kept: Option<Kept>, window| {
                // Another text (an edit) starts without a selection: the old
                // ends mean nothing in it.
                let kept = kept
                    .filter(|k| k.text == self.text)
                    .unwrap_or_else(|| new(window, cx));
                (kept.handle.clone(), kept)
            }),
            None => new(window, cx).handle,
        };
        (self.child.request_layout(window, cx), handle)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        handle: &mut Self::RequestLayoutState,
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
        handle: &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Before the text, whose links ask for the hand.
        window.set_cursor_style(CursorStyle::IBeam, hitbox);
        self.child.paint(window, cx);
        let run = TextSelectionRun::new(self.text.clone(), self.layout.clone(), bounds);
        let projection = handle.update_runs(&[run], cx);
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
