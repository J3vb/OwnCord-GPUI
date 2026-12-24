//! One pinned message: who wrote it and when, its text, Jump and Unpin.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::MessageRow;
use owncord_services::Spot;
use owncord_ui::components::AuthorTag;
use owncord_ui::kit::IconName;
use owncord_ui::{Avatar, Button, ButtonKind, Key, Text, Theme, UserText};

use super::super::messages::author_names;
use super::super::shell::ServerShell;
use super::PinsList;
use super::card_text::{card_text, written_at};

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
    let date = written_at(row, shell.models.read(cx), cx);
    let can_unpin = shell.affordances_for(row, cx).pin;
    let index = Rc::clone(&shell.names.borrow());
    let author = author_names(row, &index).0;
    let text = card_text(shell, list, row, ix, scale, cx);
    let jump = row.server_id().map(|message| {
        let (me, channel) = (cx.entity().downgrade(), row.channel);
        div()
            .flex_none()
            .debug_selector(move || format!("pin-jump-{ix}"))
            .child(
                Button::new(
                    ElementId::NamedInteger("pin-jump".into(), ix as u64),
                    ButtonKind::Secondary,
                    Text::new(Key::PinsJump),
                )
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |s, cx| s.jump_to_pin(channel, message, cx)));
                }),
            )
    });
    let unpin = can_unpin.then(|| {
        let (me, row) = (cx.entity().downgrade(), Arc::clone(row));
        div()
            .debug_selector(move || format!("pin-unpin-{ix}"))
            .child(
                Button::icon(
                    ElementId::NamedInteger("pin-unpin".into(), ix as u64),
                    IconName::X,
                    Text::new(Key::PinsUnpin),
                )
                .small()
                .on_click(move |_, cx| {
                    drop(me.update(cx, |s, cx| s.unpin(&row, cx)));
                }),
            )
    });
    div()
        .debug_selector(move || format!("pin-card-{ix}"))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(t.space.s1)
        .p(t.space.s3)
        .rounded(t.radius.md)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.space.s2)
                .min_w_0()
                .child(Avatar::new(author.clone(), px(24.)).picture(
                    index.author_picture(row, Spot("pin", i64::try_from(ix).unwrap_or(0))),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(t.space.s1)
                                .child(
                                    div()
                                        .debug_selector(move || format!("pin-author-{ix}"))
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c.header_primary)
                                        .child(UserText::new(author).0),
                                )
                                .children(AuthorTag::of(&row.byline, ("pin-author-tag", ix))),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .child(date),
                        ),
                )
                .children(jump)
                .children(unpin),
        )
        .child(text)
        .when(row.content.is_empty() && !row.attachments.is_empty(), |d| {
            d.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ReplyAttachment).resolve()),
            )
        })
        .into_any_element()
}
