//! What a block's text does under the mouse and the keyboard: the focus
//! stops of its links and the spoiler the mouse is on.

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, Entity, InteractiveText, IntoElement, ParentElement as _,
    Styled as _, TextLayout, Window, div,
};

use super::{LaidBlock, OnAction, RichAction};
use crate::link_stops::{PressLink, link_stops};

/// Where each closed spoiler is in the text, with its number.
type ClosedSpoilers = Vec<(Range<usize>, u32)>;

/// What can be clicked, one entry for each thing: a link with bold words in
/// it is several spans.
fn whole_links(clickable: &[(Range<usize>, RichAction)]) -> Vec<(Range<usize>, RichAction)> {
    let mut out: Vec<(Range<usize>, RichAction)> = Vec::new();
    for (range, action) in clickable {
        match out.last_mut() {
            Some((last, a)) if last.end == range.start && a == action => last.end = range.end,
            _ => out.push((range.clone(), action.clone())),
        }
    }
    out
}

/// A focus stop with its ring over each thing that can be clicked.
pub(super) fn stops_of(
    id: &ElementId,
    clickable: &[(Range<usize>, RichAction)],
    layout: &TextLayout,
    on_action: &OnAction,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let (ranges, actions): (Vec<_>, Vec<_>) = whole_links(clickable).into_iter().unzip();
    let on_action = Rc::clone(on_action);
    let press: PressLink = Rc::new(move |n, window, cx| {
        if let Some(a) = actions.get(n) {
            on_action(a.clone(), window, cx);
        }
    });
    link_stops(id, &ranges, layout, &press, window, cx)
}

/// Keeps in `hover` which of the `closed` spoilers the mouse is on.
pub(super) fn follow_spoilers(
    text: InteractiveText,
    hover: Entity<Option<u32>>,
    closed: ClosedSpoilers,
) -> InteractiveText {
    text.on_hover(move |at, _, _, cx| {
        let on = at.and_then(|at| closed.iter().find(|(range, _)| range.contains(&at)));
        let on = on.map(|(_, id)| *id);
        if *hover.read(cx) != on {
            hover.update(cx, |h, cx| {
                *h = on;
                cx.notify();
            });
        }
    })
}

/// The closed spoilers of `b`, and where the one under the mouse is kept;
/// nowhere while there is none.
pub(super) fn closed_spoilers(
    b: &LaidBlock,
    revealed: &HashSet<u32>,
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (ClosedSpoilers, Option<Entity<Option<u32>>>) {
    let closed: ClosedSpoilers = b
        .spans
        .iter()
        .filter_map(|s| Some((s.range.clone(), s.spoiler?)))
        .filter(|(_, id)| !revealed.contains(id))
        .collect();
    let hover =
        (!closed.is_empty()).then(|| window.use_keyed_state(id.clone(), cx, |_, _| None::<u32>));
    (closed, hover)
}

/// `text` with what is drawn over it: the emoji pictures, the rings of links.
pub(super) fn with_layers(text: impl IntoElement, layers: Vec<AnyElement>) -> AnyElement {
    if layers.is_empty() {
        return text.into_any_element();
    }
    (div().relative().child(text).children(layers)).into_any_element()
}
