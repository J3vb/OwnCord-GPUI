//! Tooltips on parts of a drawn text.
//!
//! GPUI's `InteractiveText::tooltip` shows one tooltip for the whole text:
//! going from one link to the next keeps the first one's. Here a part gets an
//! area of its own when the pointer comes to it, so what a tooltip says is
//! always what the pointer is on, and a text of a thousand parts costs no more
//! to draw than a text of one.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Bounds, DispatchPhase, Element, ElementId, GlobalElementId,
    InspectorElementId, InteractiveElement as _, IntoElement as _, LayoutId, MouseMoveEvent,
    ParentElement as _, Pixels, PlatformInput, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextLayout, Window, div,
};

use gpui_kit::component::tooltip::Tooltip;

use crate::selectable::quads;

type Tips = Rc<[(Range<usize>, SharedString)]>;

/// A drawn text with tooltips.
pub(crate) struct SpanTips {
    id: ElementId,
    layout: TextLayout,
    tips: Tips,
    child: AnyElement,
}

impl SpanTips {
    /// `child` draws a text with `layout`; each range of it says its tip. The
    /// ranges are in order.
    pub(crate) fn new(
        id: ElementId,
        layout: TextLayout,
        tips: Vec<(Range<usize>, SharedString)>,
        child: impl gpui::IntoElement,
    ) -> Self {
        Self {
            id,
            layout,
            tips: tips.into(),
            child: child.into_any_element(),
        }
    }
}

/// The part at a place of the text, with what it covers of that line.
fn part_at(layout: &TextLayout, tips: &Tips, at: Point<Pixels>) -> Option<(usize, Bounds<Pixels>)> {
    if !layout.bounds().contains(&at) {
        return None;
    }
    let index = layout.index_for_position(at).ok()?;
    let ix = tips.partition_point(|(range, _)| range.end <= index);
    let range = tips.get(ix)?.0.clone();
    if !range.contains(&index) {
        return None;
    }
    let mut start = layout.position_for_index(range.start)?;
    let mut end = layout.position_for_index(range.end)?;
    if start.y == end.y && end.x < start.x {
        // Right to left.
        std::mem::swap(&mut start, &mut end);
    }
    quads(start, end, layout.bounds(), layout.line_height())
        .into_iter()
        .find(|quad| quad.contains(&at))
        .map(|quad| (ix, quad))
}

/// The tooltip that says `text`.
fn says(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let text = text.clone();
        Tooltip::element(move |_, _| {
            let shown = text.clone();
            div()
                .debug_selector(move || format!("tooltip: {shown}"))
                .child(text.clone())
        })
        .build(window, cx)
    }
}

/// The area under the pointer, if it is on a part.
pub(crate) struct Area {
    part: (usize, Bounds<Pixels>),
    element: AnyElement,
}

impl Element for SpanTips {
    type RequestLayoutState = ();
    type PrepaintState = Option<Area>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
        let part = part_at(&self.layout, &self.tips, window.mouse_position())?;
        let (ix, quad) = part;
        let mut element = div()
            .id(ElementId::NamedInteger(
                format!("tip-{}", quad.origin.y).into(),
                ix as u64,
            ))
            .debug_selector(|| "span-tip".into())
            .w(quad.size.width)
            .h(quad.size.height)
            .tooltip(says(self.tips[ix].1.clone()))
            .into_any_element();
        element.prepaint_as_root(quad.origin, quad.size.into(), window, cx);
        Some(Area { part, element })
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        area: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        let drawn = area.as_ref().map(|area| area.part);
        if let Some(area) = area {
            area.element.paint(window, cx);
        }
        let Some(id) = id else { return };
        // Whether the pointer came to a part that had no area yet.
        let came = window.with_element_state(id, |came: Option<Rc<Cell<bool>>>, _| {
            let came = came.unwrap_or_default();
            (came.clone(), came)
        });
        if came.take() {
            // An area starts its tooltip at a move of the pointer over it, and
            // the pointer may stand still by now.
            window.defer(cx, |window, cx| {
                let still = MouseMoveEvent {
                    position: window.mouse_position(),
                    pressed_button: None,
                    modifiers: window.modifiers(),
                };
                window.dispatch_event(PlatformInput::MouseMove(still), cx);
            });
        }
        let (layout, tips) = (self.layout.clone(), self.tips.clone());
        let view = window.current_view();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Capture || event.pressed_button.is_some() {
                return;
            }
            let part = part_at(&layout, &tips, event.position);
            if part.is_some() && part != drawn {
                came.set(true);
                cx.notify(view);
            }
        });
    }
}
