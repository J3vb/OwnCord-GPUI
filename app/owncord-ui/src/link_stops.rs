//! The links of a drawn text as stops for Tab. Each is an element of no size
//! beside the text, whose ring goes around its words.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, TextLayout, Window,
    canvas, div, outline, px,
};

use crate::Theme;
use crate::selectable::quads;

/// Called with the place of the link that is pressed.
pub type PressLink = Rc<dyn Fn(usize, &mut Window, &mut App)>;

thread_local! {
    /// Where the link is that the keyboard presses now.
    static PRESSED: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
}

/// Where something opens beside a link that is being pressed: at its words
/// when the keyboard pressed it, else at the pointer.
pub fn pressed_at(window: &Window) -> Bounds<Pixels> {
    let pointer = || Bounds::new(window.mouse_position(), gpui::Size::default());
    PRESSED.get().unwrap_or_else(pointer)
}

/// The lines around the words at `range` of the text drawn with `layout`.
fn lines(layout: &TextLayout, range: &Range<usize>) -> Vec<Bounds<Pixels>> {
    let ends = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    );
    match ends {
        (Some(start), Some(end)) => quads(start, end, layout.bounds(), layout.line_height()),
        _ => Vec::new(),
    }
}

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
        let (on, words, place) = (focus.clone(), layout.clone(), range.clone());
        let ring = canvas(
            |_, _, _| (),
            move |_, (), window, cx| {
                if !on.is_focused(window) || !window.last_input_was_keyboard() {
                    return;
                }
                let color = Theme::of(cx).colors.focus_ring;
                for line in lines(&layout, &range) {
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
                .on_click(move |_, window, cx| {
                    PRESSED.set(lines(&words, &place).first().copied());
                    press(n, window, cx);
                    PRESSED.set(None);
                })
                .child(ring.size_0())
                .into_any_element(),
        );
    }
    stops
}
