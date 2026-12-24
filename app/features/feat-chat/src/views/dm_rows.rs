//! The Direct panel's Chats tab (design UI-53): a search field, the pinned
//! conversations under "Pinned" and the others under "Recent".

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::play_on_hover;
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Key, RowFocus, Text, Theme, VirtualRows};
use owncord_viewmodel::now_unix;

use super::direct::DirectDock;
use super::dm_bar::{DmPictures, count_pill, dm_face, sub_line, title_color};
use super::dm_data::ChatLine;

const ROW_H: f32 = 50.;

/// The conversations the tab lists.
struct Chats {
    /// The pinned ones, oldest pin first.
    pinned: Vec<ChannelId>,
    /// The others, most recent first.
    recent: Vec<ChannelId>,
    /// The session has open DMs, whatever the search shows of them.
    any: bool,
}

/// The tab's rows in the dock.
#[derive(Default)]
pub(super) struct ChatRows {
    /// The keyboard on them.
    keys: RowFocus,
    rows: VirtualRows<ChatRow>,
}

/// A row of the tab. A pinned chat that is no longer pinned is another row.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ChatRow {
    pinned: bool,
    /// `None` for the heading.
    chat: Option<ChannelId>,
}

/// The tab for tests: the pinned titles and the others.
pub type ChatsView = (Vec<String>, Vec<String>);

impl DirectDock {
    /// `session`'s conversations that answer to the search field.
    fn chats(&self, session: SessionId, cx: &App) -> Chats {
        let m = self.models.read(cx);
        let entries = m.direct.read(cx).entries(session);
        let query = self.chat_search.value(cx);
        let found = entries.iter().filter(|e| e.matches(&query));
        let (pinned, recent) = m.sidebar_pins.read(cx).split(session, found, |e| e.id());
        Chats {
            pinned: pinned.into_iter().map(|e| e.id()).collect(),
            recent: recent.into_iter().map(|e| e.id()).collect(),
            any: !entries.is_empty(),
        }
    }

    /// The pinned lines and the others (tests).
    fn chat_lines(&self, cx: &App) -> Option<[Vec<ChatLine>; 2]> {
        let session = self.models.read(cx).navigator.read(cx).session()?;
        let Chats { pinned, recent, .. } = self.chats(session, cx);
        let line = |id: &ChannelId| self.line(session, *id, now_unix(), cx);
        Some([pinned, recent].map(|ids| ids.iter().filter_map(line).collect()))
    }

    /// What the Chats tab lists (tests).
    pub fn chats_view(&self, cx: &App) -> Option<ChatsView> {
        let [pinned, recent] = self.chat_lines(cx)?;
        let titles = |l: &[ChatLine]| l.iter().map(|c| c.title.to_string()).collect();
        Some((titles(&pinned), titles(&recent)))
    }

    /// The last lines the Chats tab shows, in its order (tests).
    pub fn chat_previews(&self, cx: &App) -> Vec<String> {
        let lines = self.chat_lines(cx).into_iter().flatten().flatten();
        lines.map(|c| c.preview.to_string()).collect()
    }

    /// The tab's body.
    pub(super) fn chats_body(
        &self,
        session: SessionId,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let chats = self.chats(session, cx);
        if !chats.any {
            return empty("direct-empty", Key::DmEmpty, cx);
        }
        let rows = chats.rows();
        let body = if rows.is_empty() {
            empty("direct-none-found", Key::DmFindNone, cx)
        } else {
            self.chat_list(session, rows, now, cx)
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "direct-search".into())
                    .flex_none()
                    .p(t.space.s2)
                    .child(self.chat_search.render_search("direct-search".into(), cx)),
            )
            .child(body)
            .into_any_element()
    }

    /// The rows, each built while it is in view.
    fn chat_list(
        &self,
        session: SessionId,
        rows: Vec<ChatRow>,
        now: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let gap = Theme::of(cx).space.s2;
        let held = &self.chat_rows;
        held.rows.sync_focusable(rows.clone(), cx);
        held.keys.begin_in(held.rows.list());
        let chats = || {
            rows.iter()
                .enumerate()
                .filter_map(|(n, r)| Some((n, r.chat?)))
        };
        for (n, id) in chats() {
            held.keys.row_in(n, row_key(id), cx);
        }
        let nav = self.models.read(cx).navigator.read(cx);
        let (popup, main) = (nav.open_dm(), nav.main_channel());
        let active = chats().find(|&(_, id)| popup == Some(id) || main == Some(id));
        held.keys.end(active.map(|(_, id)| row_key(id)).as_ref());
        let me = cx.weak_entity();
        let list = held.rows.element(move |n, _, cx| {
            let row = rows.get(n).and_then(|row| match row.chat {
                None => Some(heading(row.pinned, cx)),
                Some(id) => {
                    let above = rows.iter().take(n).filter(|r| r.chat.is_some());
                    let ix = above.count();
                    let row = me.update(cx, |dock, cx| {
                        let line = dock.line(session, id, now, cx)?;
                        Some(dock.chat_row(n, ix, &line, cx))
                    });
                    row.ok().flatten()
                }
            });
            div().w_full().children(row).into_any_element()
        });
        div()
            .id("direct-list")
            .flex_1()
            .min_h_0()
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.chat_rows.keys.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(barred_list(
                list.px(gap).pb(gap),
                &held.rows.list(),
                Bar::List,
            ))
            .child(held.keys.entry())
            .into_any_element()
    }

    /// The conversation at `ix`, in row `n` of the list.
    fn chat_row(&self, n: usize, ix: usize, line: &ChatLine, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let hovered = SharedString::from(format!("direct-row-{ix}"));
        let badge = (line.count > 0).then(|| {
            count_pill(line.count, line.pill(), cx).group_hover(hovered.clone(), |s| s.opacity(0.))
        });
        let pictures = DmPictures::of(line, ["dm-row", "dm-row-2"]);
        let row = play_on_hover(div().id(row_key(id)), pictures.all())
            .group(hovered.clone())
            .debug_selector(move || format!("direct-row-{ix}"))
            .relative()
            .flex_none()
            .h(px(ROW_H))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .when(line.active, |d| {
                d.bg(c.bg_active).child(
                    div()
                        .debug_selector(move || format!("direct-row-active-{ix}"))
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .rounded_l(t.radius.sm)
                        .bg(c.accent),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_chat(id, Self::narrow(window), cx);
            }))
            .child(dm_face(line, pictures, px(36.), c.bg_secondary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(self.chat_row_title(ix, line, &hovered, cx))
                    .child(match &line.activity {
                        // A call and typing come before what they play.
                        Some(activity) if line.call.is_none() && !line.typing => div()
                            .debug_selector(move || format!("direct-row-activity-{ix}"))
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_positive)
                            .child(activity.clone()),
                        _ => sub_line(line, cx),
                    }),
            )
            .children(badge)
            .child(self.chat_row_close(ix, line, hovered, cx));
        let place = self.chat_rows.keys.drawn_row(n, row_key(id), cx);
        let row = place.on(row, cx);
        // A right click on a row: its DM's menu (D-133).
        let (models, shell) = (self.models.clone(), self.shell.clone());
        owncord_ui::kit::context_menu(row, move |cx| {
            super::group_dm::dm_menu_items(&models, &shell, id, cx)
        })
        .into_any_element()
    }

    /// The name, a group's member count, the mark of an open tab and the
    /// time.
    fn chat_row_title(
        &self,
        ix: usize,
        line: &ChatLine,
        hovered: &SharedString,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        // The x takes the place of the count, else of the time.
        let x_over_time = line.count == 0;
        div()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .flex_initial()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.md)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title_color(line, cx))
                    .when(line.quiet(), |d| {
                        d.debug_selector(move || format!("direct-row-quiet-{ix}"))
                    })
                    .child(line.title.clone()),
            )
            .when_some(line.members, |d, n| {
                d.child(
                    div()
                        .debug_selector(move || format!("direct-row-members-{ix}"))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(icon(IconName::Users).size(px(12.)))
                        .child(n.to_string()),
                )
            })
            .when(line.tab, |d| {
                d.child(
                    div()
                        .id(("direct-row-tab", ix))
                        .debug_selector(move || format!("direct-row-tab-{ix}"))
                        .flex_none()
                        .size(px(7.))
                        .rounded(px(2.))
                        .bg(c.accent)
                        .tooltip(owncord_ui::kit::tooltip(Text::new(Key::DmHasTab).resolve())),
                )
            })
            .child(div().flex_1())
            .when_some(line.time.clone(), |d, time| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .when(x_over_time, |d| {
                            d.group_hover(hovered.clone(), |s| s.opacity(0.))
                        })
                        .child(time),
                )
            })
    }

    /// The x shown while the row is hovered, over the count or the time.
    fn chat_row_close(
        &self,
        ix: usize,
        line: &ChatLine,
        hovered: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let words = if line.members.is_some() {
            Key::DmLeaveGroup
        } else {
            Key::DmCloseDm
        };
        div()
            .id(("direct-row-close", id.get().unsigned_abs()))
            .debug_selector(move || format!("direct-row-close-{ix}"))
            .absolute()
            .right(t.space.s2)
            .top(px((ROW_H - 22.) / 2.))
            .size(px(22.))
            .rounded(t.radius.sm)
            .bg(c.bg_active)
            .flex()
            .items_center()
            .justify_center()
            .text_color(c.text_normal)
            .opacity(0.)
            .group_hover(hovered, |s| s.opacity(1.))
            .tooltip(owncord_ui::kit::tooltip(Text::new(words).resolve()))
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let skip_ask = ev.modifiers().shift;
                drop(this.shell.update(cx, |s, cx| {
                    if skip_ask {
                        s.close_dm(id, cx);
                    } else {
                        s.ask_leave(id, window, cx);
                    }
                }));
            }))
            .child(icon(IconName::X).size(px(12.)))
    }
}

impl Chats {
    /// The rows from the top. Without pins there is one list, and a heading
    /// says nothing.
    fn rows(&self) -> Vec<ChatRow> {
        let headed = !self.pinned.is_empty();
        let mut rows = Vec::with_capacity(self.pinned.len() + self.recent.len() + 2);
        for (pinned, ids) in [(true, &self.pinned), (false, &self.recent)] {
            if headed && !ids.is_empty() {
                rows.push(ChatRow { pinned, chat: None });
            }
            rows.extend(ids.iter().map(|&id| ChatRow {
                pinned,
                chat: Some(id),
            }));
        }
        rows
    }
}

fn heading(pinned: bool, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let key = if pinned { Key::DmPinned } else { Key::DmRecent };
    div()
        .flex_none()
        .px(t.space.s2)
        .pt(t.space.s2)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(Text::new(key).resolve().to_uppercase())
        .into_any_element()
}

/// Names a chat among the rows the keyboard goes through.
fn row_key(chat: ChannelId) -> ElementId {
    ("direct-row", chat.get().unsigned_abs()).into()
}

fn empty(name: &'static str, words: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || name.into())
        .flex_1()
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.text.md)
        .text_color(t.colors.text_muted)
        .child(Text::new(words).resolve())
        .into_any_element()
}
