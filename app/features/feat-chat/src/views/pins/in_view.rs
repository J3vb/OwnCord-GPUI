//! Many pinned messages: the cards in view are built, the others are not.

use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement as _, ParentElement as _, Pixels,
    Styled as _, div,
};
use owncord_client::types::MessageId;
use owncord_ui::{Key, Text, Theme, VirtualRows};

use super::super::popout::{Body, spaced};
use super::super::shell::ServerShell;
use super::blocked::Shown;
use super::{Slot, blocked, card};

/// A card with the gap below it is higher than this: it holds a picture of
/// 24 px and its own edge.
pub(super) const LEAST_CARD: f32 = 56.;

/// What makes a line of the cards the same one: what it holds, and whether
/// it has the space of an end around it.
#[derive(PartialEq, Eq, Hash)]
pub(in super::super) struct PinLine {
    holds: Holds,
    ends: (bool, bool),
}

#[derive(PartialEq, Eq, Hash)]
enum Holds {
    Title,
    Message(Option<MessageId>),
    /// That messages of blocked people are left out.
    LeftOut,
}

/// The lines above the cards.
fn above(slot: Slot) -> usize {
    usize::from(slot == Slot::Thread)
}

impl Shown {
    /// The lines of the list: a title over a thread's.
    pub(super) fn lines(&self, slot: Slot) -> Vec<PinLine> {
        let messages = self.rows.iter().map(|r| Holds::Message(r.server_id()));
        let mut holds: Vec<_> = (0..above(slot)).map(|_| Holds::Title).collect();
        holds.extend(messages);
        holds.extend((self.left_out > 0).then_some(Holds::LeftOut));
        let last = holds.len().saturating_sub(1);
        (holds.into_iter().enumerate())
            .map(|(ix, holds)| PinLine {
                holds,
                ends: (ix == 0, ix == last),
            })
            .collect()
    }
}

/// The [`Shown::lines`] of `shown`, which are those of the list in `slot`,
/// each built while it is in view, with `edge` around them.
pub(super) fn cards_in_view(
    drawn: &VirtualRows<PinLine>,
    slot: Slot,
    shown: Shown,
    edge: Pixels,
    cx: &Context<ServerShell>,
) -> Body {
    let me = cx.weak_entity();
    let above = above(slot);
    let count = above + shown.rows.len() + usize::from(shown.left_out > 0);
    let list = drawn.element(move |line, window, cx| {
        let scale = window.scale_factor();
        let row = match line.checked_sub(above) {
            None => Some(thread_pins_title(cx)),
            Some(ix) => {
                let build = |s: &mut ServerShell, cx: &mut Context<ServerShell>| {
                    let Some(row) = shown.rows.get(ix) else {
                        return blocked::line(slot, shown.left_out, cx);
                    };
                    let list = match slot {
                        Slot::Channel => &s.pins,
                        Slot::Thread => &s.thread_pins,
                    };
                    Some(card(s, list.as_ref()?, row, ix, scale, cx))
                };
                me.update(cx, build).ok().flatten()
            }
        };
        let row = row.unwrap_or_else(|| div().into_any_element());
        let gap = Theme::of(cx).space.s2;
        spaced(line, line + 1 == count, edge, gap, row).into_any_element()
    });
    Body::in_view(list, &drawn.list())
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
