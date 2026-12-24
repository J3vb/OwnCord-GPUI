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
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, ChannelKind, JumpLanding, SessionId, ThreadRow};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::streamer;
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{Button, ButtonKind, Key, RowFocus, Text, Theme, relative_text};
use owncord_viewmodel::thread_pages::{PagesFoot, ThreadPages};
use owncord_viewmodel::{Popout, now_unix, parse_rfc3339};

use super::popout::{Frame, popout};
use super::shell::ServerShell;
use super::thread_panel::replies;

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
    let pages = &list.pages;
    let mut body = Vec::new();
    let keys = &shell.popout_rows;
    keys.begin();
    for (rows, title, id) in [
        (pages.open(), Key::ThreadsActive, "threads-active"),
        (pages.archived(), Key::ThreadsArchived, "threads-archived"),
    ] {
        if rows.is_empty() {
            continue;
        }
        body.push(heading(title, id, cx));
        body.extend(rows.iter().map(|t| {
            // The row as it is now, while the thread is still known.
            let now = (shell.models.read(cx).threads.read(cx))
                .get(list.session, t.id)
                .map(Arc::clone);
            row(&now.unwrap_or_else(|| Arc::clone(t)), keys, cx)
        }));
    }
    keys.end(None);
    body.extend(foot(pages.foot(), cx));
    let frame = Frame {
        id: "threads-panel",
        icon: IconName::MessageSquare,
        title: Key::ThreadsTitle,
        close: Key::ThreadsClose,
        count: None,
    };
    Some(popout(shell, frame, body, window, cx))
}

fn heading(title: Key, id: &'static str, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .px(t.space.s2)
        .pt(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(title).resolve().to_uppercase())
        .into_any_element()
}

/// One thread: its name, how many replies it has and when the last one came.
fn row(thread: &ThreadRow, keys: &RowFocus, cx: &Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id = thread.id;
    let last = (thread.last_message_at.as_deref()).unwrap_or(&thread.created_at);
    let mut detail = replies(thread.replies()).to_string();
    if let Some(unix) = parse_rfc3339(last) {
        detail.push_str(" \u{b7} ");
        detail.push_str(&relative_text(unix, now_unix()));
    }
    let glyph = if thread.archived {
        IconName::Archive
    } else {
        IconName::MessageSquare
    };
    let name = ElementId::Name(format!("thread-row-{id}").into());
    (keys.row(name.clone(), cx).on(div().id(name), cx))
        .debug_selector(move || format!("thread-row-{id}"))
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .px(t.space.s3)
        .py(t.space.s2)
        .rounded(t.radius.md)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .child(
            icon(glyph)
                .flex_none()
                .size(px(16.))
                .text_color(c.text_muted),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(streamer::line(&thread.name, cx).0),
        )
        .child(
            div()
                .flex_none()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(detail),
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
    let me = cx.entity().downgrade();
    Some(
        div()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(t.space.s2)
            .p(t.space.s2)
            .when_some(line, |d, (key, id)| {
                d.child(
                    div()
                        .debug_selector(move || id.into())
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(key).resolve()),
                )
            })
            .when_some(button, |d, key| {
                d.child(
                    div().debug_selector(|| "threads-more".into()).child(
                        Button::new("threads-more", ButtonKind::Secondary, Text::new(key))
                            .small()
                            .on_click(move |_, cx| {
                                drop(me.update(cx, |s, cx| s.read_threads(cx)));
                            }),
                    ),
                )
            })
            .into_any_element(),
    )
}
