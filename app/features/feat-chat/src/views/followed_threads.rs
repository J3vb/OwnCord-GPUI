//! The threads the viewer follows, under their channel in the sidebar
//! (UI-78): the one with the newest reply first, a few at most, then
//! "N more". A click opens the channel with the thread beside it; the
//! right-click menu reads or unfollows the thread.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/channelRowModel.ts` and
//! `sidebar/threadMenu.ts`.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ChannelId, ChannelRow, SessionId, ThreadAction, ThreadRow};
use owncord_ui::components::{ChannelGlyph, ChannelRowView, tree_line, under_channel};
use owncord_ui::kit::{IconName, MenuItem, context_menu};
use owncord_ui::streamer;
use owncord_ui::{Key, Text, Theme};

use super::channel_menu::MenuSource;
use super::shell::ServerShell;

/// Threads shown under a channel before the rest folds into "N more".
pub(super) const MAX_ROWS: usize = 5;

/// The threads under `channel`, none while it waits for the viewer's consent.
fn followed<'a>(
    shell: &'a ServerShell,
    session: SessionId,
    channel: &ChannelRow,
    cx: &'a App,
) -> &'a [Arc<ThreadRow>] {
    // A thread's name tells what its channel hides.
    if channel.needs_age_consent() {
        return &[];
    }
    let threads = &shell.models.read(cx).threads;
    threads.read(cx).followed(session, channel.id)
}

fn thread_key(thread: ChannelId) -> (&'static str, u64) {
    ("followed-thread", thread.get().unsigned_abs())
}

fn more_key(parent: ChannelId) -> (&'static str, u64) {
    ("more-threads", parent.get().unsigned_abs())
}

/// Names what [`rows`] draws among the rows the keyboard goes through.
pub(super) fn keys(
    shell: &ServerShell,
    session: SessionId,
    channel: &ChannelRow,
    cx: &App,
) -> Vec<ElementId> {
    let (parent, threads) = (channel.id, followed(shell, session, channel, cx));
    let all = shell.all_threads.contains(&(session, parent));
    let shown = if all { threads.len() } else { MAX_ROWS };
    let ids = threads.iter().take(shown).map(|t| thread_key(t.id).into());
    let more = (threads.len() > MAX_ROWS).then(|| more_key(parent).into());
    ids.chain(more).collect()
}

/// The rows under `channel`, in row `ix` of the list; a muted channel's
/// threads look as quiet as it.
pub(super) fn rows(
    shell: &ServerShell,
    ix: usize,
    session: SessionId,
    channel: &ChannelRow,
    muted: bool,
    cx: &Context<ServerShell>,
) -> Vec<AnyElement> {
    let m = shell.models.read(cx);
    let (parent, threads) = (channel.id, followed(shell, session, channel, cx));
    let (activity, open) = (m.activity.read(cx), m.navigator.read(cx).thread_panel());
    let list = (session, parent);
    let all = shell.all_threads.contains(&list);
    let keys = &shell.channel_rows.keys;
    let shown = if all { threads.len() } else { MAX_ROWS };
    let mut out: Vec<AnyElement> = threads
        .iter()
        .take(shown)
        .map(|t| {
            let (id, me) = (t.id, cx.entity().downgrade());
            let (unread, mentions) = activity.unread(session, id);
            let row = ChannelRowView::new(
                thread_key(id),
                streamer::line(&t.name, cx),
                ChannelGlyph::Thread,
            )
            .active(open == Some(id))
            .unread(unread > 0 && !muted, mentions)
            .muted(muted)
            .focus(keys.drawn_row(ix, thread_key(id), cx))
            .on_click(move |_, cx| {
                drop(me.update(cx, |s, cx| s.open_followed(parent, id, cx)));
            });
            let menu = shell.menu_source(session);
            let el = div()
                .id(("thread-menu", id.get().unsigned_abs()))
                .debug_selector(move || format!("followed-thread-{id}"))
                .child(row);
            context_menu(el, move |cx| menu.thread(id, cx)).into_any_element()
        })
        .collect();
    if threads.len() > MAX_ROWS {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let label = if all {
            Text::new(Key::ThreadFewerFollowed)
        } else {
            let rest = threads.len().saturating_sub(MAX_ROWS);
            Text::new(Key::ThreadMoreFollowed).arg("n", rest.to_string())
        };
        let more = more_key(parent);
        let row = (keys.drawn_row(ix, more, cx).on(div().id(more), cx))
            .debug_selector(move || format!("more-threads-{parent}"))
            .relative()
            .min_h(t.layout.row(px(24.)))
            .pl(px(36.))
            .pr(px(6.))
            .py(px(2.))
            .line_height(px(20.))
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .child(tree_line(c.border_strong))
            .child(label.resolve())
            .on_click(move |_, _, cx| {
                drop(me.update(cx, |s, cx| {
                    if !s.all_threads.remove(&list) {
                        s.all_threads.insert(list);
                    }
                    cx.notify();
                }));
            });
        out.push(under_channel(c.border_strong).child(row).into_any_element());
    }
    out
}

impl MenuSource {
    /// The menu of a followed thread's row.
    fn thread(&self, thread: ChannelId, cx: &App) -> Vec<MenuItem> {
        let m = self.models.read(cx);
        let (unread, mentions) = m.activity.read(cx).unread(self.session, thread);
        let waiting = if unread > 0 || mentions > 0 {
            vec![thread]
        } else {
            Vec::new()
        };
        let (chat, session) = (self.chat.clone(), self.session);
        vec![
            self.mark_read(Key::MenuMarkRead, waiting),
            MenuItem::new(Text::new(Key::ThreadUnfollow), move |_, cx| {
                let action = ThreadAction::Follow {
                    thread,
                    follow: false,
                };
                let answer = chat.thread_action(session, action, cx);
                super::rename_thread::report(answer, cx);
            })
            .icon(IconName::BellOff)
            .disabled(super::offline::is_offline(&self.models, cx)),
        ]
    }
}

impl ServerShell {
    /// Opens `parent` with `thread` beside it.
    fn open_followed(&mut self, parent: ChannelId, thread: ChannelId, cx: &mut Context<Self>) {
        self.select_channel(parent, cx);
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if n.open_thread(thread) {
                cx.notify();
            }
        });
    }

    /// The menu of a followed thread's row (tests).
    pub fn followed_menu(&self, thread: ChannelId, cx: &App) -> Vec<MenuItem> {
        let session = self.models.read(cx).navigator.read(cx).session();
        session.map_or_else(Vec::new, |s| self.menu_source(s).thread(thread, cx))
    }
}
