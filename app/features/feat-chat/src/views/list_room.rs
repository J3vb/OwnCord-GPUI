//! The room over the message box, where its autocomplete list hangs.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{IntoElement, Pixels, Styled as _, canvas};

/// Notes how much of the pane is above the box: the list hangs there, and
/// the pane cuts what sticks out.
pub(super) fn note_room(room: &Rc<Cell<Option<Pixels>>>) -> impl IntoElement + use<> {
    let room = Rc::clone(room);
    canvas(
        move |bounds, window, _| {
            room.set(Some(bounds.top() - window.content_mask().bounds.top()));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}
