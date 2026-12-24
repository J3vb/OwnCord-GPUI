//! Many pinned messages: the cards in view are built, the others are not.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement as _, List, ParentElement as _, Pixels,
    Styled as _, div,
};
use owncord_client::types::{MessageId, MessageRow};
use owncord_ui::{Key, Text, Theme, VirtualRows};

use super::super::popout::spaced;
use super::super::shell::ServerShell;
use super::card;

/// A card with the gap below it is higher than this: it holds a picture of
/// 24 px and its own edge.
pub(super) const LEAST_CARD: f32 = 56.;

/// What makes a line of the cards the same one: the message, `None` for the
/// title, and whether it has the space of an end around it.
#[derive(PartialEq, Eq, Hash)]
pub(in super::super) struct PinLine {
    message: Option<MessageId>,
    ends: (bool, bool),
}

/// The lines of `rows`, under the title when they have it.
pub(super) fn lines(rows: &[Arc<MessageRow>], titled: bool) -> Vec<PinLine> {
    let title = titled.then_some(None);
    let messages: Vec<_> = (title.into_iter())
        .chain(rows.iter().map(|r| r.server_id()))
        .collect();
    let last = messages.len().saturating_sub(1);
    (messages.into_iter().enumerate())
        .map(|(ix, message)| PinLine {
            message,
            ends: (ix == 0, ix == last),
        })
        .collect()
}

/// The [`lines`] of `rows`, each built while it is in view, with `edge`
/// around them.
pub(super) fn cards_in_view(
    drawn: &VirtualRows<PinLine>,
    rows: Rc<[Arc<MessageRow>]>,
    titled: bool,
    edge: Pixels,
    cx: &Context<ServerShell>,
) -> List {
    let me = cx.weak_entity();
    let before = usize::from(titled);
    drawn.element(move |line, window, cx| {
        let scale = window.scale_factor();
        let row = match line.checked_sub(before) {
            None => Some(thread_pins_title(cx)),
            Some(ix) => rows
                .get(ix)
                .and_then(|row| me.update(cx, |s, cx| card(s, row, ix, scale, cx)).ok()),
        };
        let last = line + 1 == rows.len() + before;
        let row = row.unwrap_or_else(|| div().into_any_element());
        spaced(line, last, edge, row, cx).into_any_element()
    })
}

pub(super) fn thread_pins_title(cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(Key::ThreadPins).resolve().to_uppercase())
        .into_any_element()
}
