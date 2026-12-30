//! The threads of the main pane's channel (UI-80): a pop-out like the pinned
//! messages, opened by the top bar's Threads button. The open threads come
//! first, then the archived ones, page by page. A press on one opens it
//! beside the chat and closes the list.
//!
//! What it shows is that of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/threads/ThreadList.ts` and `threadListPanel.ts`.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ChannelKind, JumpLanding, SessionId, ThreadRow};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::streamer;
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{Key, RowHandle, Text, Theme, pressable};
use owncord_viewmodel::thread_pages::{PagesFoot, ThreadPages};
use owncord_viewmodel::{Popout, now_unix, parse_rfc3339};

use super::popout::{Body, Frame, most_height, popout, spaced};
use super::shell::ServerShell;
use super::thread_panel::{ago, count_label};

/// A thread's row with the gap below it is higher than this: a line of text
/// with 8 px above and below.
const LEAST_ROW: f32 = 36.;

/// A line of the list: what it shows.
#[derive(Clone)]
enum Shown {
    Heading(Key, &'static str),
    Thread(Arc<ThreadRow>),
    Foot(PagesFoot),
}

/// What makes a line the same one: its heading or thread, `None` for the
/// foot, and whether it has the space of an end around it.
#[derive(PartialEq, Eq, Hash)]
pub(super) struct ThreadLine {
    of: Result<ChannelId, Option<&'static str>>,
    ends: (bool, bool),
}

/// The thread list being shown. Dropping it drops its read.
pub(crate) struct ThreadsOpen {
    session: SessionId,
    channel: ChannelId,
    pages: ThreadPages,
    _read: Task<()>,
}

impl ServerShell {
    /// Whether the main pane's channel has a thread list: a text channel on a
    /// server with threads.
    pub(crate) fn offers_threads(&self, cx: &App) -> bool {
        let m = self.models.read(cx);
        self.open.as_ref().is_some_and(|open| {
            m.threads_enabled(open.session)
                && (m.shown_tree().read(cx).channel(open.channel))
                    .is_some_and(|c| c.kind == ChannelKind::Text)
        })
    }

    /// Follows the navigator: reads the first page when the list opens and
    /// drops the list, with the page still on its way, when it closes.
    pub(crate) fn sync_threads(&mut self, cx: &mut Context<Self>) {
        let nav = self.models.read(cx).navigator.read(cx);
        let shown = nav.session().zip(nav.popout_channel(Popout::Threads));
        if shown == self.threads.as_ref().map(|l| (l.session, l.channel)) {
            return;
        }
        self.threads = shown.map(|(session, channel)| ThreadsOpen {
            session,
            channel,
            pages: ThreadPages::new(),
            _read: Task::ready(()),
        });
        self.read_threads(cx);
    }

    /// Reads the next page, or the failed one again.
    fn read_threads(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.threads.as_mut() else {
            return;
        };
        let Some(query) = list.pages.start() else {
            return;
        };
        let read = self
            .chat
            .load_threads(list.session, list.channel, query, cx);
        // The list owns the read, so a page never lands in another list.
        list._read = cx.spawn(async move |this, cx| {
            let page = read.await;
            this.update(cx, |s, cx| {
                if s.threads.as_mut().is_some_and(|l| l.pages.land(page)) {
                    s.read_threads(cx);
                }
                cx.notify();
            })
            .ok();
        });
        cx.notify();
    }

    /// Opens `thread` beside the chat and closes the list. One that is no
    /// longer known is read first, which tells whether it is gone.
    fn open_listed_thread(&mut self, thread: ChannelId, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        let Some(place) = nav.session().zip(nav.main_channel()) else {
            return;
        };
        let known = m.threads.read(cx).get(place.0, thread).is_some();
        self.close_popout(cx);
        if known {
            self.show_thread(thread, cx);
            return;
        }
        let answer = self.chat.load_thread(place.0, thread, cx);
        cx.spawn(async move |this, cx| {
            let landing = answer.await;
            this.update(cx, |s, cx| {
                let nav = s.models.read(cx).navigator.read(cx);
                if nav.session().zip(nav.main_channel()) != Some(place) {
                    return;
                }
                let (kind, why) = match landing {
                    JumpLanding::Found => return s.show_thread(thread, cx),
                    JumpLanding::Gone => (ToastKind::Info, Key::ThreadEditGone),
                    JumpLanding::Failed => (ToastKind::Error, Key::ThreadsFailed),
                };
                Toast::new(kind, Text::new(why)).show(cx);
            })
            .ok();
        })
        .detach();
    }

    fn show_thread(&mut self, thread: ChannelId, cx: &mut Context<Self>) {
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_thread(thread) {
                cx.notify();
            }
        });
    }
}

/// The channel's threads in their pop-out, or `None` while it is closed.
pub(crate) fn threads_popout(
    shell: &ServerShell,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let list = shell.threads.as_ref()?;
    let shown = shown(&list.pages);
    let held = &shell.popout_rows;
    let threads = shown.iter().filter(|s| matches!(s, Shown::Thread(_)));
    let fill = px(LEAST_ROW) * threads.count() >= most_height(window, cx);
    let lines = || lines(&shown);
    let in_view = (held.threads).in_view(fill, lines, held.keys.scroll(), window, cx);
    let named = |at: usize| match shown.get(at)? {
        Shown::Thread(t) => Some(row_name(t.id)),
        _ => None,
    };
    let body = if let Some(drawn) = in_view {
        held.keys.begin_in(drawn.list());
        for (ix, name) in (0..shown.len()).filter_map(|ix| Some((ix, named(ix)?))) {
            held.keys.row_in(ix, name, cx);
        }
        held.keys.end(None);
        let (me, count) = (cx.weak_entity(), shown.len());
        let rows = drawn.element(move |ix, _, cx| {
            let line = shown.get(ix).cloned();
            let line = line.and_then(|line| draw_in(&me, ix, line, cx));
            let line = line.unwrap_or_else(|| div().into_any_element());
            let edge = Theme::of(cx).space.s2;
            spaced(ix, ix + 1 == count, edge, px(0.), line).into_any_element()
        });
        Body::in_view(rows, &drawn.list())
    } else {
        held.keys.begin();
        let place = |id, cx: &App| held.keys.row(row_name(id), cx);
        let rows = shown.into_iter();
        let rows = rows
            .filter_map(|line| draw(shell, line, place, cx))
            .collect::<Vec<_>>();
        held.keys.end(None);
        // One block, so that no gap comes between the rows.
        let list = div().flex().flex_col().children(rows);
        Body::Whole(vec![list.into_any_element()])
    };
    let frame = Frame {
        id: "threads-panel",
        icon: IconName::MessageSquare,
        title: Key::ThreadsTitle,
        close: Key::ThreadsClose,
        count: None,
    };
    Some(popout(shell, frame, body, window, cx))
}

/// What the list shows, from the top.
fn shown(pages: &ThreadPages) -> Vec<Shown> {
    let mut shown = Vec::new();
    for (rows, title, id) in [
        (pages.open(), Key::ThreadsActive, "threads-active"),
        (pages.archived(), Key::ThreadsArchived, "threads-archived"),
    ] {
        if !rows.is_empty() {
            shown.push(Shown::Heading(title, id));
            shown.extend(rows.iter().map(|t| Shown::Thread(Arc::clone(t))));
        }
    }
    if pages.foot() != PagesFoot::End {
        shown.push(Shown::Foot(pages.foot()));
    }
    shown
}

fn lines(shown: &[Shown]) -> Vec<ThreadLine> {
    let last = shown.len().saturating_sub(1);
    (shown.iter().enumerate())
        .map(|(ix, line)| ThreadLine {
            of: match line {
                Shown::Heading(_, id) => Err(Some(*id)),
                Shown::Thread(t) => Ok(t.id),
                Shown::Foot(_) => Err(None),
            },
            ends: (ix == 0, ix == last),
        })
        .collect()
}

/// Line `ix` of a list that draws what is in view.
fn draw_in(
    shell: &WeakEntity<ServerShell>,
    ix: usize,
    line: Shown,
    cx: &mut App,
) -> Option<AnyElement> {
    let line = shell.update(cx, |shell, cx| {
        let keys = &shell.popout_rows.keys;
        let place = |id, cx: &App| keys.drawn_row(ix, row_name(id), cx);
        draw(shell, line, place, cx)
    });
    line.ok().flatten()
}

/// `line` drawn; `place` gives the keyboard's place on a thread's row.
fn draw(
    shell: &ServerShell,
    line: Shown,
    place: impl Fn(ChannelId, &App) -> RowHandle,
    cx: &Context<ServerShell>,
) -> Option<AnyElement> {
    match line {
        Shown::Heading(title, id) => Some(heading(title, id, cx)),
        Shown::Thread(t) => {
            // The row as it is now, while the thread is still known.
            let session = shell.threads.as_ref()?.session;
            let known = shell.models.read(cx).threads.read(cx);
            let now = known.get(session, t.id).map(Arc::clone);
            Some(row(&now.unwrap_or(t.clone()), place(t.id, cx), cx))
        }
        Shown::Foot(pages) => foot(pages, cx),
    }
}

fn row_name(thread: ChannelId) -> ElementId {
    ElementId::Name(format!("thread-row-{thread}").into())
}

fn heading(title: Key, id: &'static str, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .px(px(8.))
        .pt(px(6.))
        .pb(px(4.))
        .text_size(t.text.xs)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(title).resolve().to_uppercase())
        .into_any_element()
}

/// One thread: its name, how many replies it has and when the last one came.
fn row(thread: &ThreadRow, place: RowHandle, cx: &Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id = thread.id;
    let last = (thread.last_message_at.as_deref()).unwrap_or(&thread.created_at);
    let mut detail = count_label(thread.replies()).to_string();
    if let Some(unix) = parse_rfc3339(last) {
        detail.push_str(" \u{b7} ");
        detail.push_str(&ago(unix, now_unix()));
    }
    let glyph = if thread.archived {
        IconName::Archive
    } else {
        IconName::MessageSquare
    };
    (place.on(div().id(row_name(id)), cx))
        .debug_selector(move || format!("thread-row-{id}"))
        .flex_none()
        .flex()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(t.radius.sm)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .child(
            // Beside the name, not the line under it.
            div()
                .flex_none()
                .h(t.text.sm * 1.4)
                .flex()
                .items_center()
                .child(icon(glyph).size(px(14.)).text_color(c.text_muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(t.text.sm)
                        .line_height(t.text.sm * 1.4)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_normal)
                        .child(streamer::line(&thread.name, cx).0),
                )
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(detail),
                ),
        )
        .on_click(cx.listener(move |s, _, _, cx| s.open_listed_thread(id, cx)))
        .into_any_element()
}

/// What stands under the threads: a line, a button, or both.
fn foot(foot: PagesFoot, cx: &Context<ServerShell>) -> Option<AnyElement> {
    let (line, button) = match foot {
        PagesFoot::Loading => (Some((Key::ThreadsLoading, "threads-loading")), None),
        PagesFoot::Failed => (
            Some((Key::ThreadsFailed, "threads-failed")),
            Some(Key::ThreadsRetry),
        ),
        PagesFoot::Empty => (Some((Key::ThreadsEmpty, "threads-empty")), None),
        PagesFoot::More => (None, Some(Key::ThreadsMore)),
        PagesFoot::Archived => (None, Some(Key::ThreadsShowArchived)),
        PagesFoot::End => return None,
    };
    let t = *Theme::of(cx);
    let c = t.colors;
    let me = cx.entity().downgrade();
    Some(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_start()
            .when_some(line, |d, (key, id)| {
                d.child(
                    div()
                        .debug_selector(move || id.into())
                        .p(px(8.))
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(Text::new(key).resolve()),
                )
            })
            .when_some(button, |d, key| {
                d.child(
                    pressable(div().id("threads-more"), cx)
                        .debug_selector(|| "threads-more".into())
                        .mx(px(8.))
                        .my(px(4.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(t.radius.sm)
                        .bg(c.bg_hover)
                        .text_size(t.text.sm)
                        .text_color(c.text_normal)
                        .cursor_pointer()
                        .child(Text::new(key).resolve())
                        .on_click(move |_, _, cx| {
                            drop(me.update(cx, |s, cx| s.read_threads(cx)));
                        }),
                )
            })
            .into_any_element(),
    )
}
