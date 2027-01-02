//! The direct messages in the channel list of a phone: a group of their own
//! under the channels of the server.
//!
//! After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/dmFolder.ts`.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::components::{CategoryHeader, in_group, small_row};
use owncord_ui::kit::{Button, IconName, MenuItem, context_menu, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{DirectTab, GroupKey, now_unix};

use crate::views::direct::DirectDock;
use crate::views::dm_bar::count_pill;
use crate::views::dm_data::Pill;
use crate::views::dm_rows::{ChatRow, Place, row_key};
use crate::views::shell::ServerShell;

/// The group as it is drawn.
pub(in crate::views) struct DirectRows {
    session: SessionId,
    folded: bool,
    unread: u32,
    rows: Vec<DirectRow>,
}

/// What makes a row of it the same one.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::views) enum DirectRow {
    Head,
    People,
    Requests,
    Find,
    Chat(ChatRow),
}

/// What the folded group is saved under. No category has an empty name.
fn fold_key() -> GroupKey {
    GroupKey::Named(Arc::from(""))
}

impl DirectRows {
    /// The conversations of `session`.
    pub(in crate::views) fn new(shell: &ServerShell, session: SessionId, cx: &App) -> Self {
        let m = shell.models.read(cx);
        let dock = shell.dock().read(cx);
        let folded = (m.server_key(session, cx))
            .is_some_and(|server| m.layout.read(cx).folded(server, &fold_key()));
        let mut rows = vec![DirectRow::Head, DirectRow::People, DirectRow::Requests];
        if !folded {
            rows.push(DirectRow::Find);
        }
        let chats = dock.chats(session, cx).rows().into_iter();
        let stays = |row: &ChatRow| !folded || stays(dock, session, row.chat, cx);
        rows.extend(chats.filter(stays).map(DirectRow::Chat));
        Self {
            session,
            folded,
            unread: m.unread_counts(session, cx).direct,
            rows,
        }
    }

    /// The rows from the top.
    pub(in crate::views) fn ids(&self) -> impl Iterator<Item = (SessionId, DirectRow)> {
        self.rows.iter().map(|row| (self.session, *row))
    }

    /// The rows from the top, each by what the keyboard goes to in it.
    pub(in crate::views) fn keys(&self) -> impl Iterator<Item = (usize, Option<ElementId>)> {
        self.rows.iter().map(DirectRow::key).enumerate()
    }

    /// Row `at`, which is row `ix` of the whole list.
    pub(in crate::views) fn draw(
        &self,
        shell: &ServerShell,
        at: usize,
        ix: usize,
        cx: &mut Context<ServerShell>,
    ) -> Option<AnyElement> {
        let line = Theme::of(cx).colors.border_strong;
        let drawn = match self.rows.get(at)? {
            DirectRow::Head => return Some(self.head(shell, ix, cx)),
            DirectRow::People => {
                let look = (IconName::Users, Key::DmPeople, 0);
                nav_row(shell, ix, DirectTab::People, look, cx)
            }
            DirectRow::Requests => {
                let waiting = shell.dock().read(cx).waiting(cx);
                let waiting = u32::try_from(waiting).unwrap_or(u32::MAX);
                let look = (IconName::Inbox, Key::DmRequestsRow, waiting);
                nav_row(shell, ix, DirectTab::Requests, look, cx)
            }
            DirectRow::Find => {
                let field = &shell.dock().read(cx).chat_search;
                div()
                    .debug_selector(|| "direct-folder-search".into())
                    .px(px(8.))
                    .py(px(4.))
                    .child(field.render_search("direct-folder-search".into(), cx))
                    .into_any_element()
            }
            DirectRow::Chat(row) => {
                let first = self
                    .rows
                    .iter()
                    .position(|r| matches!(r, DirectRow::Chat(_)));
                let place = Place {
                    n: at.saturating_sub(first.unwrap_or(at)),
                    pinned: row.pinned,
                    focus: (shell.channel_rows.keys).drawn_row(ix, row_key(row.chat), cx),
                    in_list: true,
                };
                let (session, chat) = (self.session, row.chat);
                shell.dock().clone().update(cx, |dock, cx| {
                    let line = dock.line(session, chat, now_unix(), cx)?;
                    Some(dock.chat_row(place, &line, cx))
                })?
            }
        };
        Some(in_group(drawn, line).into_any_element())
    }

    /// "Direct", which folds the group, with what is unread and the "+".
    fn head(&self, shell: &ServerShell, ix: usize, cx: &mut Context<ServerShell>) -> AnyElement {
        let name = head_key();
        let (folded, source) = (self.folded, shell.menu_source(self.session));
        let (me, menu) = (cx.weak_entity(), cx.weak_entity());
        let unread = (self.unread > 0).then(|| {
            count_pill(self.unread, Pill::Mention, cx)
                .debug_selector(|| "direct-folder-unread".into())
        });
        let new = div()
            .debug_selector(|| "direct-folder-new".into())
            // The header folds on a click.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Button::tool(
                    "direct-folder-new",
                    IconName::Plus,
                    Text::new(Key::DmNew),
                    (20., 14.),
                    cx,
                )
                .on_click(move |window, cx| {
                    cx.stop_propagation();
                    drop(me.update(cx, |s, cx| s.open_new_message(window, cx)));
                }),
            );
        let end = div().flex().items_center().gap(px(6.));
        let end = end.children(unread).child(new).into_any_element();
        let hover = Theme::of(cx).colors.bg_hover;
        let focus = shell.channel_rows.keys.drawn_row(ix, name.clone(), cx);
        let el = (focus.on(div().id(name), cx))
            .debug_selector(|| "direct-folder".into())
            .mt(px(8.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(
                CategoryHeader::text(Text::new(Key::Direct))
                    .folded(folded)
                    .action(end),
            )
            .on_click(move |_, _, cx| {
                source.set_folded(std::slice::from_ref(&fold_key()), !folded, cx);
            });
        context_menu(el, move |_| {
            let shell = menu.clone();
            vec![MenuItem::new(Text::new(Key::DmNew), move |window, cx| {
                drop(shell.update(cx, |s, cx| s.open_new_message(window, cx)));
            })]
        })
        .into_any_element()
    }
}

impl DirectRow {
    /// Names the row among those the keyboard goes through; the search field
    /// has a place of its own.
    fn key(&self) -> Option<ElementId> {
        match self {
            Self::Head => Some(head_key()),
            Self::People => Some(tab_key(DirectTab::People)),
            Self::Requests => Some(tab_key(DirectTab::Requests)),
            Self::Find => None,
            Self::Chat(row) => Some(row_key(row.chat)),
        }
    }
}

fn head_key() -> ElementId {
    SharedString::from("direct-folder").into()
}

fn tab_key(tab: DirectTab) -> ElementId {
    SharedString::from(tab_name(tab)).into()
}

fn tab_name(tab: DirectTab) -> &'static str {
    match tab {
        DirectTab::Chats => "direct-folder-chats",
        DirectTab::People => "direct-folder-people",
        DirectTab::Requests => "direct-folder-requests",
    }
}

/// Whether a folded group still shows `chat`: it is open, has something
/// unread, or the call in it is the one held.
fn stays(dock: &DirectDock, session: SessionId, chat: ChannelId, cx: &App) -> bool {
    let call = dock.models.read(cx).voice.read(cx).place();
    call == Some((session, chat))
        || (dock.line(session, chat, now_unix(), cx))
            .is_some_and(|line| line.active || (line.count > 0 && !line.quiet()))
}

/// The row that opens `tab` of the Direct panel.
fn nav_row(
    shell: &ServerShell,
    ix: usize,
    tab: DirectTab,
    (glyph, words, count): (IconName, Key, u32),
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let focus = (shell.channel_rows.keys).drawn_row(ix, tab_key(tab), cx);
    focus
        .on(small_row(div(), &t).id(tab_key(tab)), cx)
        .debug_selector(move || tab_name(tab).into())
        .text_color(c.text_normal)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_hover))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.close_lists();
            this.dock().update(cx, |dock, cx| dock.open_tab(tab, cx));
            cx.notify();
        }))
        .child(
            icon(glyph)
                .size(px(16.))
                .flex_none()
                .text_color(c.text_muted),
        )
        .child((div().flex_1().min_w_0().truncate()).child(Text::new(words).resolve()))
        .children((count > 0).then(|| count_pill(count, Pill::Mention, cx)))
        .into_any_element()
}
