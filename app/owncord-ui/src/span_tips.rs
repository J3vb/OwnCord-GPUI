//! Tooltips on parts of a drawn text.
//!
//! GPUI's `InteractiveText::tooltip` shows one tooltip for the whole text:
//! going from one link to the next keeps the first one's. Here every part
//! has its own area, so what a tooltip says is always what the pointer is on.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    InteractiveElement as _, IntoElement as _, LayoutId, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextLayout, Window, div,
};

use crate::selectable::quads;

/// A drawn text with tooltips.
pub(crate) struct SpanTips {
    id: ElementId,
    layout: TextLayout,
    tips: Vec<(Range<usize>, SharedString)>,
    child: AnyElement,
}

impl SpanTips {
    /// `child` draws a text with `layout`; each range of it says its tip.
    pub(crate) fn new(
        id: ElementId,
        layout: TextLayout,
        tips: Vec<(Range<usize>, SharedString)>,
        child: impl gpui::IntoElement,
    ) -> Self {
        Self {
            id,
            layout,
            tips,
            child: child.into_any_element(),
        }
    }
}

impl Element for SpanTips {
    type RequestLayoutState = ();
    /// One area per line a part covers.
    type PrepaintState = Vec<AnyElement>;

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
        let mut areas = Vec::new();
        for (range, tip) in &self.tips {
            let ends = (
                self.layout.position_for_index(range.start),
                self.layout.position_for_index(range.end),
            );
            let (Some(start), Some(end)) = ends else {
                continue;
            };
            for quad in quads(start, end, self.layout.bounds(), self.layout.line_height()) {
                let mut area = div()
                    .id(("tip", areas.len()))
                    .debug_selector(|| "span-tip".into())
                    .w(quad.size.width)
                    .h(quad.size.height)
                    .tooltip(crate::kit::tooltip(tip.clone()))
                    .into_any_element();
                area.prepaint_as_root(quad.origin, quad.size.into(), window, cx);
                areas.push(area);
            }
        }
        areas
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        areas: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        for area in areas {
            area.paint(window, cx);
        }
    }
}
