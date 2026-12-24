//! What other views draw to say where the toasts have to stay clear.

use gpui::{Bounds, IntoElement, Pixels, Styled as _, canvas};

use super::{Marks, Toasts};

/// Marks the element it is put in as the bottom bar, or as a card in the
/// corner over it: the toasts sit above the highest one in this frame.
pub fn above_here() -> impl IntoElement {
    mark(|marks, bounds| {
        let higher = marks.bar.filter(|bar| bar.top() <= bounds.top());
        marks.bar = Some(higher.unwrap_or(bounds));
    })
}

/// Marks the element it is put in as the DM popup: the toasts sit beside it
/// in this frame.
pub fn beside_here() -> impl IntoElement {
    mark(|marks, bounds| marks.popup = Some(bounds))
}

fn mark(set: fn(&mut Marks, Bounds<Pixels>)) -> impl IntoElement {
    canvas(
        move |bounds, _, cx| {
            if let Some(toasts) = Toasts::global(cx) {
                toasts.update(cx, |t, _| set(&mut t.marks, bounds));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}
