//! The main pane: channel header, the message list (`MessageList`) and the
//! composer. Rich text, attachments and the hover toolbar arrive with
//! lanes B and C.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{MessageKey, RowState};
use owncord_ui::components::{Delivery, MessageRowView};
use owncord_ui::{
    Key, LinkOpen, RenderRow, RichAction, RichText, RichTextView, Text, Theme, UserText,
    link_to_open,
};
use owncord_viewmodel::{Date, TimeLabel, ViewModels, WindowRow, now_unix, time_label};

use super::rich::{ChatResolve, NameIndex};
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

/// Spoilers the reader opened, per message; one open window's worth.
pub(crate) type Revealed = Rc<RefCell<HashMap<MessageKey, Rc<HashSet<u32>>>>>;

/// The names rows resolve; the shell swaps in a new index when they change.
pub(crate) type Names = Rc<RefCell<Rc<NameIndex>>>;

/// What the main pane's rows need besides the row: `today` names "Today"
/// and "Yesterday", `models` resolve mentions, `shell` acts on clicks.
pub(crate) struct RowContext {
    pub(crate) today: Rc<Cell<Date>>,
    pub(crate) models: Entity<ViewModels>,
    pub(crate) shell: WeakEntity<ServerShell>,
    pub(crate) revealed: Revealed,
    pub(crate) names: Names,
}

/// Draws the main pane's rows.
pub(crate) fn row_renderer(ctx: RowContext) -> RenderRow {
    let ctx = Rc::new(ctx);
    Rc::new(move |r, ix, _, cx| row(r, ix, &ctx, cx))
}

fn row(r: &WindowRow, ix: usize, ctx: &Rc<RowContext>, cx: &mut App) -> AnyElement {
    let time = match (r.starts_group, r.local_time) {
        (true, Some(local)) => time_text(time_label(local, ctx.today.get())),
        _ => SharedString::default(),
    };
    let key = r.row.key;
    let revealed = ctx.revealed.borrow().get(&key).cloned().unwrap_or_default();
    let color = delivery(&r.row.state).body_color(&Theme::of(cx).colors);
    let body = {
        let index = Rc::clone(&ctx.names.borrow());
        let resolve = ChatResolve {
            index: &index,
            tz: ctx.models.read(cx).tz(),
            now: now_unix(),
        };
        RichTextView::new(
            ElementId::NamedInteger("message-body".into(), ix as u64),
            &r.row.rich,
            &r.row.mentions,
            &resolve,
        )
    };
    let on_ctx = Rc::clone(ctx);
    let rich = Arc::clone(&r.row.rich);
    let body = body
        .revealed(revealed)
        .text_color(color)
        .on_action(move |action, window, cx| on_action(&on_ctx, key, &rich, action, window, cx));
    // No per-row spacing that depends on the row's place: the list caches
    // each row's height, so the list itself carries the bottom padding.
    div()
        .debug_selector(move || format!("message-row-{ix}"))
        .child(MessageRowView::new(
            UserText::new(r.row.author_name.to_string()),
            body,
            time,
            r.starts_group,
        ))
        .into_any_element()
}

fn on_action(
    ctx: &RowContext,
    key: MessageKey,
    rich: &RichText,
    action: RichAction,
    window: &mut Window,
    cx: &mut App,
) {
    match action {
        RichAction::Spoiler(id) => {
            let mut map = ctx.revealed.borrow_mut();
            let set = map.entry(key).or_default();
            if !set.contains(&id) {
                Rc::make_mut(set).insert(id);
                window.refresh();
            }
        }
        RichAction::Link(ix) => match link_to_open(rich, ix) {
            LinkOpen::Open(url) => cx.open_url(&url),
            // The ask before leaving for an untrusted host is a later
            // screen; until then such a link stays shut.
            LinkOpen::Confirm { .. } | LinkOpen::Refused => {}
        },
        RichAction::Channel(channel) | RichAction::Message { channel, .. } => {
            // The jump to the message itself comes with history jumps.
            drop(
                ctx.shell
                    .update(cx, |shell, cx| shell.select_channel(channel, cx)),
            );
        }
        // Profiles and invites are screens of later lanes.
        RichAction::User(_) | RichAction::Invite { .. } => {}
    }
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
    let messages = div()
        .flex_1()
        .min_h_0()
        .when_some(shell.open.as_ref(), |d, open| d.child(open.list.clone()));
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
