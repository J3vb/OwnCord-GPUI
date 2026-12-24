//! The threads the viewer follows, under their channel in the sidebar
//! (UI-78): the one with the newest reply first, a few at most, then
//! "N more". A click opens the channel with the thread beside it; the
//! right-click menu reads or unfollows the thread.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/channelRowModel.ts` and
//! `sidebar/threadMenu.ts`.

use gpui::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ChannelId, SessionId, ThreadAction};
use owncord_ui::components::{ChannelGlyph, ChannelRowView};
use owncord_ui::kit::{IconName, MenuItem, context_menu};
use owncord_ui::{Key, Text, Theme, UserText};

use super::channel_menu::MenuSource;
use super::shell::ServerShell;

/// Threads shown under a channel before the rest folds into "N more".
const MAX_ROWS: usize = 5;

/// The rows under `parent`, none while it waits for the viewer's consent; a
/// muted channel's threads look as quiet as it.
pub(super) fn rows(
    shell: &ServerShell,
    session: SessionId,
    parent: ChannelId,
    muted: bool,
    cx: &Context<ServerShell>,
) -> Vec<AnyElement> {
    let m = shell.models.read(cx);
    // A thread's name tells what its channel hides.
    if (m.channel(session, parent)).is_some_and(|c| c.needs_age_consent()) {
        return Vec::new();
    }
    let threads = m.threads.read(cx).followed(session, parent);
    let (activity, open) = (m.activity.read(cx), m.navigator.read(cx).thread_panel());
    let list = (session, parent);
    let all = shell.all_threads.contains(&list);
    let keys = &shell.channel_rows;
    let shown = if all { threads.len() } else { MAX_ROWS };
    let mut out: Vec<AnyElement> = threads
        .iter()
        .take(shown)
        .map(|t| {
            let (id, me) = (t.id, cx.entity().downgrade());
            let (unread, mentions) = activity.unread(session, id);
            let row = ChannelRowView::new(
                ("followed-thread", id.get().unsigned_abs()),
                UserText::new(t.name.to_string()),
                ChannelGlyph::Thread,
            )
            .active(open == Some(id))
            .unread(unread > 0 && !muted, mentions)
            .muted(muted)
            .focus(keys.row(("followed-thread", id.get().unsigned_abs()), cx))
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
        let more = ElementId::from(("more-threads", parent.get().unsigned_abs()));
        out.push(
            (keys.row(more.clone(), cx).on(div().id(more), cx))
                .debug_selector(move || format!("more-threads-{parent}"))
                .ml(px(66.))
                .py(px(3.))
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .cursor_pointer()
                .hover(move |s| s.text_color(c.text_normal))
                .child(label.resolve())
                .on_click(move |_, _, cx| {
                    drop(me.update(cx, |s, cx| {
                        if !s.all_threads.remove(&list) {
                            s.all_threads.insert(list);
                        }
                        cx.notify();
                    }));
                })
                .into_any_element(),
        );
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
