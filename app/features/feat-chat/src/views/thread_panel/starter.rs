//! The message a thread hangs on, over its replies, with their count.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::types::{ChannelKind, MessageRow, ThreadRow, WindowKey};
use owncord_services::Spot;
use owncord_ui::components::AuthorTag;
use owncord_ui::kit::tooltip;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Avatar, Key, RichAction, RichTextView, Text, Theme, UserText, time_text};
use owncord_viewmodel::{Date, ShownAgain, local_time, now_unix, parse_rfc3339};

use super::super::blocked_run::run_line;
use super::super::messages::{EMOJI_DECODE, author_color, author_names, follow};
use super::super::rich::{ChatResolve, physical};
use super::{OpenThread, Starter, ThreadPanel, count_label};

/// The most height the starter's text takes above the replies; a longer one
/// scrolls.
const STARTER_HEIGHT: gpui::Pixels = px(120.);

impl ThreadPanel {
    /// Hides the starter of somebody blocked, or shows it.
    fn fold_starter(&mut self, fold: bool, cx: &mut Context<Self>) {
        let blocks = self.models.read(cx).blocks.clone();
        if let Some(open) = &mut self.open {
            open.shown_again = ShownAgain::default();
            if !fold {
                open.shown_again.show(blocks.read(cx), open.session);
            }
            cx.notify();
        }
    }
}

/// The starter, or the line that stands for one that is not to be had: its
/// name and words.
fn starter(
    panel: &ThreadPanel,
    thread: &ThreadRow,
    cx: &App,
) -> (Option<Arc<MessageRow>>, Option<(&'static str, Key)>) {
    let read = &panel.starter;
    let m = panel.models.read(cx);
    let starter: Option<Arc<MessageRow>> = thread.starter.and_then(|id| {
        m.open_window(WindowKey(thread.parent))
            .and_then(|w| w.read(cx).row_by_id(id).map(|r| Arc::clone(&r.row)))
    });
    // A forum post has no starter: its first message is in the list.
    let forum = (m.shown_tree().read(cx).channel(thread.parent))
        .is_some_and(|c| c.kind == ChannelKind::Forum);
    let deleted = !forum
        && match thread.starter {
            None => true,
            Some(id) => m
                .open_window(WindowKey(thread.parent))
                .is_some_and(|w| w.read(cx).was_deleted(id)),
        };
    let starter = starter.or_else(|| match read {
        Starter::Read { row, .. } if !deleted => row.clone(),
        _ => None,
    });
    let unavailable =
        !forum && !deleted && starter.is_none() && matches!(read, Starter::Read { .. });
    let note = if deleted {
        Some(("thread-starter-deleted", Key::ThreadStarterDeleted))
    } else {
        unavailable.then_some(("thread-starter-unavailable", Key::ThreadStarterUnavailable))
    };
    (starter, note)
}

/// The starter message above the replies, then their count. That of somebody
/// blocked folds as it does in the chat (UI-190).
pub(super) fn starter_view(
    panel: &ThreadPanel,
    thread: Option<&ThreadRow>,
    open: &OpenThread,
    scale: f32,
    cx: &Context<ThreadPanel>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let Some(thread) = thread else {
        return div().into_any_element();
    };
    let (starter, note) = starter(panel, thread, cx);
    let blocks = panel.models.read(cx).blocks.read(cx);
    let blocked = (starter.as_ref())
        .filter(|r| r.kind.is_none() && blocks.is_blocked(open.session, r.author));
    let without = open.shown_again.left_out(blocks, open.session);
    let folded = blocked.is_some_and(|r| without.contains(&r.author));
    let me = cx.weak_entity();
    let fold = blocked.map(|_| {
        run_line("starter", (1, !folded), true, cx, move |cx| {
            drop(me.update(cx, |p, cx| p.fold_starter(!folded, cx)));
        })
    });
    let starter = starter.filter(|_| !folded);
    div()
        .debug_selector(|| "thread-start".into())
        .flex()
        .flex_col()
        .gap(t.space.s2)
        .flex_none()
        .px(t.space.s4)
        .py(t.space.s3)
        .when_some(note, |d, (id, key)| {
            d.child(
                div()
                    .debug_selector(move || id.into())
                    .italic()
                    .text_color(c.text_muted)
                    .child(Text::new(key).resolve()),
            )
        })
        .children(fold)
        .children(starter.map(|row| message(panel, &row, open, scale, cx)))
        .child(
            div()
                .debug_selector(|| "thread-count".into())
                .pt(t.space.s2)
                .border_t_1()
                .border_color(c.border)
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(count_label(thread.replies())),
        )
        .into_any_element()
}

fn message(
    panel: &ThreadPanel,
    row: &MessageRow,
    open: &OpenThread,
    scale: f32,
    cx: &App,
) -> AnyElement {
    let (models, names) = (&panel.models, &panel.names);
    let (t, m) = (*Theme::of(cx), models.read(cx));
    let c = t.colors;
    let index = Rc::clone(&names.borrow());
    let author = author_names(row, &index).0;
    let resolve = ChatResolve {
        index: &index,
        tz: m.tz(),
        times: m.times.read(cx),
        now: now_unix(),
        emoji: Some((cx, physical(EMOJI_DECODE, scale))),
        streaming: owncord_ui::streamer::on(cx),
        soonest: Cell::default(),
    };
    let text = RichTextView::new(
        ElementId::Name("thread-starter-text".into()),
        &row.rich,
        &row.mentions,
        &resolve,
    )
    .revealed(open.starter_open.borrow().in_text(&row.rich));
    let (open, shell, models, rich) = (
        Rc::clone(&open.starter_open),
        panel.shell.clone(),
        models.clone(),
        Arc::clone(&row.rich),
    );
    let text = text.on_action(move |action, window, cx| match action {
        RichAction::Spoiler(id) => {
            open.borrow_mut().open_spoiler(&rich, id);
            window.refresh();
        }
        other => follow(&shell, &models, &rich, other, window, cx),
    });
    let heading = name_line(row, author.clone(), &resolve, panel.today.get(), cx);
    let files = row.attachments.iter().map(|a| {
        div()
            .truncate()
            .text_ellipsis_middle()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(UserText::new(shown_file_name(&a.filename)).0)
    });
    div()
        .debug_selector(|| "thread-starter".into())
        .flex()
        .gap(t.space.s3)
        .child(
            Avatar::new(author, px(40.)).picture(
                names
                    .borrow()
                    .author_picture(row, Spot("thread-starter", 0)),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(heading)
                .child(
                    div()
                        .id("thread-starter-scroll")
                        .debug_selector(|| "thread-starter-text".into())
                        .max_h(STARTER_HEIGHT)
                        .overflow_y_scroll()
                        .child(
                            div()
                                .debug_selector(|| "thread-starter-words".into())
                                .child(text),
                        )
                        .with_bar(Bar::List),
                )
                .children(files),
        )
        .into_any_element()
}

/// The starter's author and when it was sent.
fn name_line(
    row: &MessageRow,
    author: String,
    resolve: &ChatResolve<'_>,
    today: Date,
    cx: &App,
) -> Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    let sent = parse_rfc3339(&row.timestamp).and_then(|unix| local_time(unix, resolve.tz));
    let time = sent.map(|local| {
        let label = resolve.times.time_label(local, today);
        let full = resolve.times.full_date_time(local);
        div()
            .id("thread-starter-time")
            .debug_selector(|| "thread-starter-time".into())
            .flex_none()
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .tooltip(tooltip(full.into()))
            .child(time_text(label))
    });
    let color = author_color(row, resolve.index, cx).unwrap_or(c.header_primary);
    div()
        .flex()
        .items_baseline()
        .gap(t.space.s2)
        .child(
            div()
                .debug_selector(|| "thread-starter-author".into())
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .child(UserText::new(author).0),
        )
        .children(AuthorTag::of(&row.byline, "thread-starter-tag"))
        .children(time)
}
