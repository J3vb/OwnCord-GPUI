//! The Direct panel's Chats tab (design UI-53): a search field and every
//! conversation, the pinned ones first.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/direct-messages/{directPanel,sidebarDmRow}.ts`.

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ListSizingBehavior, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::play_on_hover;
use owncord_ui::scroll_bar::{Bar, barred_fitting_list};
use owncord_ui::{Key, RowFocus, RowHandle, Text, Theme, VirtualRows};
use owncord_viewmodel::now_unix;

use super::direct::DirectDock;
use super::dm_bar::{DmPictures, count_pill, dm_face};
use super::dm_data::{ChatLine, Pill};

/// The conversations the tab lists.
pub(super) struct Chats {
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
pub(super) struct ChatRow {
    pub(super) pinned: bool,
    pub(super) chat: ChannelId,
}

/// Where a conversation's row stands.
pub(super) struct Place {
    /// Which conversation it is, from the top.
    pub(super) n: usize,
    pub(super) pinned: bool,
    pub(super) focus: RowHandle,
    /// In the channel list of a phone: a larger picture, and the marks under
    /// the time.
    pub(super) in_list: bool,
}

/// The tab for tests: the pinned titles and the others.
pub type ChatsView = (Vec<String>, Vec<String>);

impl DirectDock {
    /// `session`'s conversations that answer to the search field.
    pub(super) fn chats(&self, session: SessionId, cx: &App) -> Chats {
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
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(|| "direct-search".into())
                    .flex_none()
                    .py(px(4.))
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
        let held = &self.chat_rows;
        held.rows.sync_focusable(rows.clone(), cx);
        held.keys.begin_in(held.rows.list());
        for (n, row) in rows.iter().enumerate() {
            held.keys.row_in(n, row_key(row.chat), cx);
        }
        let nav = self.models.read(cx).navigator.read(cx);
        let (popup, main) = (nav.open_dm(), nav.main_channel());
        let active = rows
            .iter()
            .find(|r| popup == Some(r.chat) || main == Some(r.chat));
        held.keys.end(active.map(|r| row_key(r.chat)).as_ref());
        let me = cx.weak_entity();
        let list = held.rows.element(move |n, _, cx| {
            let row = rows.get(n).and_then(|&row| {
                let drawn = me.update(cx, |dock, cx| {
                    let line = dock.line(session, row.chat, now, cx)?;
                    let place = Place {
                        n,
                        pinned: row.pinned,
                        focus: dock.chat_rows.keys.drawn_row(n, row_key(row.chat), cx),
                        in_list: false,
                    };
                    Some(dock.chat_row(place, &line, cx))
                });
                drawn.ok().flatten()
            });
            div().w_full().children(row).into_any_element()
        });
        let list = list.with_sizing_behavior(ListSizingBehavior::Infer);
        div()
            .id("direct-list")
            .min_h_0()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.chat_rows.keys.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(barred_fitting_list(list, &held.rows.list(), Bar::List))
            .child(held.keys.entry())
            .into_any_element()
    }

    /// The conversation in row `ix` of the list.
    pub(super) fn chat_row(
        &self,
        place: Place,
        line: &ChatLine,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (ix, in_list) = (place.n, place.in_list);
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = line.id;
        let pictures = DmPictures::of(line, ["dm-row", "dm-row-2"]);
        let (face, above) = if in_list { (42., 10.) } else { (32., 6.) };
        let time = line.time.clone().map(|time| {
            div()
                .flex_none()
                .self_start()
                .text_size(t.text.xxs)
                .text_color(c.text_faint)
                .child(time)
        });
        let marks = row_marks(&place, line, cx);
        let row = play_on_hover(div().id(row_key(id)), pictures.all())
            .debug_selector(move || format!("direct-row-{ix}"))
            .relative()
            .flex_none()
            .mx(px(8.))
            .my(px(1.))
            .px(px(8.))
            .py(px(above))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(t.radius.sm)
            .text_color(c.text_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .when(line.active, |d| {
                d.bg(c.bg_active)
                    .text_color(c.header_primary)
                    .child(mark("direct-row-active", ix))
            })
            .when(line.tab, |d| {
                d.border_l_2()
                    .border_color(c.border_control)
                    .child(mark("direct-row-tab", ix))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_chat(id, Self::narrow(window, cx), cx);
                if in_list {
                    this.close_list(cx);
                }
            }))
            .child(dm_face(line, pictures, px(face), c.bg_secondary))
            .child(row_text(ix, line, cx))
            .map(|d| {
                if !in_list {
                    return d.children(time).children(marks);
                }
                let marks = div().flex().items_center().gap(px(6.)).children(marks);
                d.child(
                    (div().flex_none().self_stretch().flex().flex_col())
                        .items_end()
                        .justify_between()
                        .children(time)
                        .child(marks),
                )
            });
        let row = place.focus.on(row, cx);
        // A right click on a row: its DM's menu (D-133).
        let (models, shell) = (self.models.clone(), self.shell.clone());
        owncord_ui::kit::context_menu(row, move |cx| {
            super::group_dm::dm_menu_items(&models, &shell, id, cx)
        })
        .into_any_element()
    }
}

/// The call, the pin and the number at the end of a conversation's row.
fn row_marks(place: &Place, line: &ChatLine, cx: &App) -> Vec<AnyElement> {
    let (c, id, ix) = (Theme::of(cx).colors, line.id, place.n);
    let pill = match line.pill() {
        Pill::Muted => Pill::Muted,
        Pill::Mention | Pill::Unread => Pill::Mention,
    };
    let call = line.call.map(|_| {
        div()
            .debug_selector(move || format!("dm-call-mark-{id}"))
            .flex_none()
            .text_color(c.text_positive)
            .child(icon(IconName::Phone).size(px(14.)))
            .into_any_element()
    });
    let pin = place.pinned.then(|| {
        div()
            .debug_selector(move || format!("direct-row-pinned-{ix}"))
            .flex_none()
            .text_color(c.text_muted)
            .child(icon(IconName::Pin).size(px(12.)))
            .into_any_element()
    });
    let count = (line.count > 0).then(|| count_pill(line.count, pill, cx).into_any_element());
    [call, pin, count].into_iter().flatten().collect()
}

/// Says in the tests which row carries a mark.
fn mark(name: &'static str, ix: usize) -> impl IntoElement {
    div()
        .debug_selector(move || format!("{name}-{ix}"))
        .absolute()
}

/// The name, what they play or hear, and the last line.
fn row_text(ix: usize, line: &ChatLine, cx: &App) -> gpui::Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    let small = |words: gpui::SharedString| div().truncate().text_size(t.text.xs).child(words);
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .truncate()
                .text_size(t.text.md)
                .font_weight(FontWeight::SEMIBOLD)
                .when(line.quiet(), |d| {
                    d.debug_selector(move || format!("direct-row-quiet-{ix}"))
                        .opacity(0.45)
                })
                .child(line.title.clone()),
        )
        .children(line.activity.clone().map(|words| {
            small(words)
                .debug_selector(move || format!("direct-row-activity-{ix}"))
                .text_color(c.text_positive)
        }))
        .child(small(line.preview.clone()).text_color(c.text_muted))
}

impl Chats {
    /// The rows from the top, the pinned ones first.
    pub(super) fn rows(&self) -> Vec<ChatRow> {
        let pinned = self.pinned.iter().map(|&chat| (true, chat));
        let recent = self.recent.iter().map(|&chat| (false, chat));
        pinned
            .chain(recent)
            .map(|(pinned, chat)| ChatRow { pinned, chat })
            .collect()
    }
}

/// Names a chat among the rows the keyboard goes through.
pub(super) fn row_key(chat: ChannelId) -> ElementId {
    ("direct-row", chat.get().unsigned_abs()).into()
}

fn empty(name: &'static str, words: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || name.into())
        .flex_1()
        .mx(px(4.))
        .my(px(8.))
        .text_color(t.colors.text_muted)
        .child(Text::new(words).resolve())
        .into_any_element()
}
