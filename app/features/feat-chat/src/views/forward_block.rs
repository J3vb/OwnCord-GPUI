//! A forwarded message (UI-101): a bar at the left, "Forwarded" over what
//! the message says, and under it where and when the original was posted. The
//! block names no author. "Jump" shows only while the original exists and
//! its channel is known here.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/message-list/forwardBlock.ts`.

use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    div, px,
};
use owncord_client::types::{ChannelId, MessageForward, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, streamer, time_text};
use owncord_viewmodel::{ViewModels, server_time_label};

use super::shell::ServerShell;

/// "#games" or "@heron", as far as the viewer knows the place.
fn place(m: &ViewModels, session: SessionId, id: ChannelId, cx: &App) -> Option<SharedString> {
    if let Some(dm) = m.direct.read(cx).entry(session, id) {
        return Some(format!("@{}", dm.title).into());
    }
    if let Some(thread) = m.threads.read(cx).get(session, id) {
        return Some(format!("#{}", streamer::line(&thread.name, cx).0).into());
    }
    let tree = m.shown_tree().read(cx);
    let row = (tree.session() == Some(session)).then(|| tree.channel(id))??;
    Some(format!("#{}", row.name).into())
}

/// `body` inside the frame of a forwarded message.
pub(crate) fn framed(
    body: AnyElement,
    forward: &MessageForward,
    ix: usize,
    session: SessionId,
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let m = models.read(cx);
    let known = place(m, session, forward.source_channel_id, cx);
    let when = server_time_label(&forward.source_timestamp.0, m.times.read(cx), m.tz());
    let from: Vec<SharedString> = (known.iter().cloned()).chain(when.map(time_text)).collect();
    let jump = known.and(forward.source_message_id).map(|message| {
        let (shell, channel) = (shell.clone(), forward.source_channel_id);
        owncord_ui::pressable(div().id(("forward-jump", ix)), cx)
            .debug_selector(move || format!("forward-jump-{ix}"))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_link)
            .cursor_pointer()
            .child(Text::new(Key::ForwardJump).resolve())
            .on_click(move |_, _, cx| {
                drop(shell.update(cx, |s, cx| s.jump_to(channel, message, cx)));
            })
    });
    let line = || {
        div()
            .flex()
            .items_center()
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
    };
    div()
        .debug_selector(move || format!("forward-{ix}"))
        .my(px(2.))
        .pl(t.space.s3)
        .border_l_4()
        .border_color(t.colors.border_control)
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            line()
                .gap(t.space.s1)
                .italic()
                .child(icon(IconName::Forward).size(px(14.)))
                .child(Text::new(Key::Forwarded).resolve()),
        )
        .child(body)
        .child(
            line()
                .gap(t.space.s2)
                .child(
                    div()
                        .debug_selector(move || format!("forward-from-{ix}"))
                        .child(from.join(" \u{b7} ")),
                )
                .children(jump),
        )
        .into_any_element()
}
