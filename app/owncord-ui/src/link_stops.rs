//! The links of a drawn text as stops for Tab. Each is an element of no size
//! beside the text, whose ring goes around its words.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, BorderStyle, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, TextLayout, Window, canvas,
    div, outline, px,
};

use crate::Theme;
use crate::selectable::quads;

/// Called with the place of the link that is pressed.
pub type PressLink = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The stops for the links at `ranges` of the text drawn with `layout`, none
/// where [`crate::with_stops`] says so. Enter and Space call `press`. They go
/// after the text into a `relative` parent of it; `id` names the text.
pub fn link_stops(
    id: &ElementId,
    ranges: &[Range<usize>],
    layout: &TextLayout,
    press: &PressLink,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    if !crate::row_focus::stops() {
        return Vec::new();
    }
    let mut stops = Vec::with_capacity(ranges.len());
    for (n, range) in ranges.iter().enumerate() {
        // By place in the text: opening a spoiler takes a stop away.
        let name = format!("link-{}", range.start);
        let id = ElementId::NamedChild(Arc::new(id.clone()), name.into());
        let focus =
            window.use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(true));
        let focus = focus.read(cx).clone();
        let (press, range, layout) = (Rc::clone(press), range.clone(), layout.clone());
        let on = focus.clone();
        let ring = canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                if !on.is_focused(window) || !window.last_input_was_keyboard() {
                    return;
                }
                let ends = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                );
                let (Some(start), Some(end)) = ends else {
                    return;
                };
                let color = Theme::of(cx).colors.focus_ring;
                for line in quads(start, end, layout.bounds(), layout.line_height()) {
                    let ring = outline(line, color, BorderStyle::Solid).corner_radii(px(3.));
                    window.paint_quad(ring.border_widths(px(2.)));
                }
            },
        );
        stops.push(
            div()
                .id(id)
                .absolute()
                .top_0()
                .left_0()
                .size_0()
                .track_focus(&focus)
                .on_click(move |_, window, cx| press(n, window, cx))
                .child(ring.size_0())
                .into_any_element(),
        );
    }
    stops
}
