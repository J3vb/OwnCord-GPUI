//! The main pane: channel header, the plain-text message list on GPUI's
//! `ListState`, and the composer. Rich text, attachments and the hover
//! toolbar arrive with lanes B and C.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, list, prelude::FluentBuilder as _, px,
};
use owncord_client::types::RowState;
use owncord_ui::components::{Delivery, MessageRowView};
use owncord_ui::{Key, Text, Theme, UserText};
use owncord_viewmodel::{TimeLabel, time_label};

use super::shell::ServerShell;

fn delivery(state: &RowState) -> Delivery {
    match state {
        RowState::Delivered => Delivery::Delivered,
        RowState::Pending => Delivery::Pending,
        RowState::Failed(_) => Delivery::Failed,
    }
}

fn time_text(label: TimeLabel) -> SharedString {
    match label {
        TimeLabel::Today(time) => Text::new(Key::DateToday).arg("time", time).resolve(),
        TimeLabel::Yesterday(time) => Text::new(Key::DateYesterday).arg("time", time).resolve(),
        TimeLabel::Other(s) => s.into(),
    }
}

fn row(shell: &ServerShell, ix: usize, cx: &gpui::App) -> AnyElement {
    let Some(open) = &shell.open else {
        return div().into_any_element();
    };
    let Some(r) = open.window.read(cx).rows().get(ix) else {
        return div().into_any_element();
    };
    let time = match (r.starts_group, r.local_time) {
        (true, Some(local)) => time_text(time_label(local, shell.today)),
        _ => SharedString::default(),
    };
    // No per-row spacing that depends on the row's place: the list caches
    // each row's height, so the list itself carries the bottom padding.
    div()
        .debug_selector(move || format!("message-row-{ix}"))
        .child(MessageRowView::new(
            UserText::new(r.row.author_name.to_string()),
            UserText::new(r.row.content.to_string()),
            time,
            r.starts_group,
            delivery(&r.row.state),
        ))
        .into_any_element()
}

/// The main pane card.
pub fn main_pane(
    shell: &ServerShell,
    _window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let channel = shell
        .open_channel()
        .and_then(|id| shell.models.read(cx).tree.read(cx).channel(id).cloned());
    let (name, topic): (SharedString, Option<SharedString>) = channel.map_or_else(
        || (SharedString::default(), None),
        |ch| {
            (
                ch.name.to_string().into(),
                ch.topic
                    .as_ref()
                    .filter(|t| !t.is_empty())
                    .map(|t| t.to_string().into()),
            )
        },
    );
    let messages = list(
        shell.list.clone(),
        cx.processor(|this, ix, _window, cx| row(this, ix, cx)),
    )
    .flex_1()
    .min_h_0()
    .pb(t.space.s4);
    div()
        .debug_selector(|| "main-pane".into())
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(t.radius.lg)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .overflow_hidden()
        .child(
            div()
                .h(t.layout.header_height)
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .text_color(c.channel_icon)
                        .text_size(t.text.xl)
                        .child("#"),
                )
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_size(t.text.lg)
                        .text_color(c.header_primary)
                        .child(name),
                )
                .when_some(topic, |d, topic| {
                    d.child(div().w(px(1.)).h(px(24.)).mx(t.space.s2).bg(c.border))
                        .child(
                            div()
                                .truncate()
                                .text_size(t.text.md)
                                .text_color(c.text_muted)
                                .child(topic),
                        )
                }),
        )
        .child(messages)
        .child(
            div()
                .debug_selector(|| "composer".into())
                .flex_none()
                .px(t.space.s4)
                .pb(t.space.s6)
                .child(shell.composer.render("composer".into())),
        )
}
