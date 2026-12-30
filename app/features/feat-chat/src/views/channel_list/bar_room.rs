//! The room the rows leave for the bar: a list that fits has none.

use gpui::{AnyElement, Context, IntoElement as _, ListState, Pixels, Styled as _, canvas, px};

/// The bar beside the rows and its space to the edge.
const BAR: Pixels = px(9.);

fn is_long(list: &ListState) -> bool {
    list.max_offset_for_scrollbar().y > px(0.)
}

/// The room for the bar, by the last draw of `list`, and what draws `T` again
/// when this draw needs another; that stands after the list.
pub(super) fn beside<T: 'static>(list: ListState, cx: &Context<T>) -> (Pixels, AnyElement) {
    let long = is_long(&list);
    let me = cx.entity().downgrade();
    let look = canvas(
        move |_, _, cx| {
            if is_long(&list) != long {
                cx.defer(move |cx| drop(me.update(cx, |_, cx| cx.notify())));
            }
        },
        |_, (), _, _| {},
    );
    let room = if long { BAR } else { px(0.) };
    (room, look.absolute().size_0().into_any_element())
}
