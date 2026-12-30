//! One pinned message: who wrote it and when, its text, Jump and Unpin.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::MessageRow;
use owncord_services::Spot;
use owncord_ui::components::AuthorTag;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Avatar, Key, Text, Theme, UserText, focus_ring, pressable};

use super::super::messages::author_names;
use super::super::shell::ServerShell;
use super::PinsList;
use super::card_text::{card_text, written_on};

pub(super) fn card(
    shell: &ServerShell,
    list: &PinsList,
    row: &Arc<MessageRow>,
    ix: usize,
    scale: f32,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let date = written_on(row, shell.models.read(cx), cx);
    let can_unpin = shell.affordances_for(row, cx).pin;
    let index = Rc::clone(&shell.names.borrow());
    let author = author_names(row, &index).0;
    let text = card_text(shell, list, row, ix, scale, cx);
    let jump = row.server_id().map(|message| {
        let (me, channel) = (cx.entity().downgrade(), row.channel);
        action(
            ("pin-jump", ix),
            IconName::ExternalLink,
            Key::PinsJump,
            c.text_normal,
            cx,
        )
        .on_click(move |_, _, cx| {
            drop(me.update(cx, |s, cx| s.jump_to_pin(channel, message, cx)));
        })
    });
    let unpin = can_unpin.then(|| {
        let (me, row) = (cx.entity().downgrade(), Arc::clone(row));
        action(("pin-unpin", ix), IconName::X, Key::PinsUnpin, c.red, cx).on_click(
            move |_, _, cx| {
                drop(me.update(cx, |s, cx| s.unpin(&row, cx)));
            },
        )
    });
    let head = div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(
            div()
                .debug_selector(move || format!("pin-author-{ix}"))
                .truncate()
                .text_size(t.text.md)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.text_normal)
                .child(UserText::new(author.clone()).0),
        )
        .children(AuthorTag::of(&row.byline, ("pin-author-tag", ix)))
        .child(div().flex_1())
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(date),
        );
    let only_files = row.content.is_empty() && !row.attachments.is_empty();
    let line = t.text.sm * 1.4;
    let body = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(t.space.s1)
        .child(head)
        .child(
            div()
                .text_size(t.text.sm)
                .line_height(line)
                .text_color(c.text_muted)
                // Three lines, as the current client shows.
                .max_h(line * 3.)
                .overflow_hidden()
                .child(text),
        )
        .when(only_files, |d| {
            d.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ReplyAttachment).resolve()),
            )
        });
    let avatar = Avatar::new(author, px(32.))
        .picture(index.author_picture(row, Spot("pin", i64::try_from(ix).unwrap_or(0))));
    div()
        .debug_selector(move || format!("pin-card-{ix}"))
        .group(CARD)
        .relative()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .gap(px(12.))
        .p(px(12.))
        .rounded(t.radius.md)
        .bg(c.bg_secondary)
        .border_l_3()
        .border_color(c.yellow)
        .hover(|s| s.bg(c.bg_hover))
        .child(avatar)
        .child(body)
        .child(
            div()
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .flex()
                .gap(t.space.s1)
                .children(jump)
                .children(unpin),
        )
        .into_any_element()
}

/// The hover group of one card.
const CARD: &str = "pin-card";

/// A button of a card, seen under the pointer and with the keyboard on it.
fn action(
    id: (&'static str, usize),
    glyph: IconName,
    name: Key,
    ink: Hsla,
    cx: &App,
) -> Stateful<Div> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let (kind, ix) = id;
    let ring = focus_ring(cx);
    pressable(
        div().id(ElementId::NamedInteger(kind.into(), ix as u64)),
        cx,
    )
    .debug_selector(move || format!("{kind}-{ix}"))
    .size(px(28.))
    .flex()
    .items_center()
    .justify_center()
    .rounded(t.radius.sm)
    .bg(c.bg_primary)
    .border_1()
    .border_color(c.border)
    .text_color(c.text_muted)
    .cursor_pointer()
    // Not invisible, which Tab would pass by.
    .opacity(0.)
    .group_hover(CARD, |s| s.opacity(1.))
    .focus_visible(move |s| s.opacity(1.).shadow(ring))
    .hover(move |s| s.bg(c.bg_hover).text_color(ink))
    .tooltip(tooltip(Text::new(name).resolve()))
    .child(icon(glyph).size(px(14.)))
}
