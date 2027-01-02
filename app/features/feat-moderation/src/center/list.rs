//! A queue drawn: its list and lines, the open item's side, the filter, and
//! what each tab adds to them.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme};

use super::ModerationCenter;
use crate::center::queue::{Load, Queue, Said, Source};
use crate::parts::{button, hint_key};

pub(super) mod rows;

/// The height of a row of the list.
const ROW: f32 = 56.;
/// The height of the word that the list is an old one.
const STALE: f32 = 80.;
/// The part of the window the list takes at most.
const LIST_SHARE: f32 = 0.4;

impl ModerationCenter {
    /// One tab: what it is, its filter, the list and under it the open item.
    pub(super) fn queue<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let list = self.list(queue, window, cx);
        let said = said(queue, cx);
        let pane = self.pane(queue, window, cx);
        let q = queue.read(cx);
        let count = (q.rows().ready()).map(|rows| S::count(q.filter(), rows.len()).resolve());
        let block = || div().flex_none();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(said)
            .child(
                div()
                    .id("mod-pane")
                    .debug_selector(|| "mod-pane".into())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(t.space.s4)
                    .py(t.space.s3)
                    .flex()
                    .flex_col()
                    .gap(t.space.s2)
                    .text_size(t.text.lg)
                    .child(
                        block()
                            .text_color(t.colors.text_muted)
                            .child(Text::new(S::INTRO).resolve()),
                    )
                    .child(filter_menu(queue, cx))
                    .children(count.map(|count| {
                        block()
                            .debug_selector(|| "mod-count".into())
                            .text_color(t.colors.text_muted)
                            .child(count)
                    }))
                    .child(list)
                    .when(!pane.is_empty(), |d| {
                        let open = block().border_t_1().border_color(t.colors.border);
                        d.child(open.pt(t.space.s2).children(pane))
                    }),
            )
            .into_any_element()
    }

    /// The line in row `ix` of the list.
    fn line<S: Drafts>(
        &self,
        ix: usize,
        queue: &Entity<Queue<S>>,
        line: Line,
        open: Option<&str>,
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = open == Some(line.id.as_str());
        let sel = row_name(&line.id);
        let handle = self.keys.drawn_row(ix, SharedString::from(sel.clone()), cx);
        let (queue, id) = (queue.clone(), line.id.clone());
        let row = div().id(SharedString::from(sel.clone()));
        let muted = |text: SharedString| div().min_w_0().truncate().child(text);
        (handle.on(row, cx))
            .debug_selector(move || sel.clone())
            .h(px(ROW))
            .pl(t.space.s2 + px(3.))
            .pr(t.space.s2)
            .relative()
            .flex()
            .flex_col()
            .justify_center()
            .border_b_1()
            .border_color(c.border)
            .cursor_pointer()
            .when(on, |d| {
                let bar = div().absolute().left_0().top_0().bottom_0().w(px(3.));
                d.bg(c.bg_active).child(bar.bg(c.accent))
            })
            .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .child(
                div()
                    .truncate()
                    .text_size(t.text.lg)
                    .text_color(c.header_primary)
                    .child(line.title),
            )
            .child(
                div()
                    .flex()
                    .gap(t.space.s3)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .children(line.who.map(muted))
                    .child(muted(line.state))
                    .child(muted(line.time)),
            )
            .on_click(move |_, _, cx| queue.update(cx, |q, cx| q.open(&id, cx)))
            .into_any_element()
    }

    /// What stands under the list.
    fn pane<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let q = queue.read(cx);
        let mut out = Vec::new();
        match q.detail() {
            None => {}
            Some(Load::Loading) => out.push(hint_key(S::DETAIL_LOADING, cx)),
            Some(Load::Failed) => {
                let queue = queue.clone();
                out.push(hint_key(S::DETAIL_FAILED, cx));
                out.push(div().h(t.space.s2).into_any_element());
                out.push(button(
                    "mod-detail-retry",
                    ButtonKind::Secondary,
                    Key::ModRetry,
                    None,
                    false,
                    Rc::new(move |_, cx| queue.update(cx, Queue::retry_detail)),
                ));
            }
            Some(Load::Ready(_)) => {
                if q.outside_list() {
                    out.push(hint_key(S::OUTSIDE_LIST, cx));
                }
                out.extend(S::draw(self, window, cx));
            }
        }
        out
    }
}

/// The id of the row of item `id`.
fn row_name(id: &str) -> String {
    format!("mod-row-{id}")
}

/// The words for the last answer. They stand over everything and don't
/// scroll: the button that was pressed may be far down.
fn said<S: Drafts>(queue: &Entity<Queue<S>>, cx: &App) -> Option<AnyElement> {
    let t = *Theme::of(cx);
    let (text, good) = queue.read(cx).said().and_then(S::say)?;
    let line = div()
        .debug_selector(|| "mod-said".into())
        .px(t.space.s3)
        .py(t.space.s2)
        .rounded(t.radius.sm)
        .bg(t.colors.bg_secondary)
        .border_l_2()
        .border_color(if good { t.colors.green } else { t.colors.red })
        .text_size(t.text.sm)
        .text_color(t.colors.text_normal)
        .child(text.resolve());
    let around = div().flex_none().px(t.space.s4).pt(t.space.s4);
    Some(around.child(line).into_any_element())
}

/// A row of a list.
pub(crate) struct Line {
    pub(super) id: String,
    pub(super) title: SharedString,
    pub(super) who: Option<SharedString>,
    pub(super) state: SharedString,
    pub(super) time: SharedString,
}

/// What the screen needs of a tab beside its [`Source`].
pub(crate) trait Drafts: Source {
    const FILTERS: &'static [(Self::Filter, Key)];
    const LIST_LOADING: Key;
    const LIST_FAILED: Key;
    const INTRO: Key;
    const DETAIL_LOADING: Key;
    const DETAIL_FAILED: Key;
    const OUTSIDE_LIST: Key;

    /// "3 reports open or in review".
    fn count(filter: Self::Filter, count: usize) -> Text;
    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line;
    /// The words for the last answer, and whether it is good news.
    fn say(said: &Said<Self>) -> Option<(Text, bool)>;
    /// The open item.
    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement>;
    /// Another item is open: its fields hold what was typed for it.
    fn moved(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    );
    /// The open item was read: what was typed for it can be changed only
    /// while the user may send it.
    fn lock(center: &mut ModerationCenter, window: &mut Window, cx: &mut Context<ModerationCenter>);
    /// Whether `write` sends what was typed for the item.
    fn takes_note(write: &Self::Write) -> bool;
    /// `write` worked: its own fields are empty again.
    fn sent(
        center: &mut ModerationCenter,
        write: &Self::Write,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    );
}

/// "Show" and the filter in use, with the others in a menu.
fn filter_menu<S: Drafts>(queue: &Entity<Queue<S>>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let now = queue.read(cx).filter();
    let items = S::FILTERS.iter().map(|&(filter, label)| {
        let queue = queue.clone();
        MenuItem::new(Text::new(label), move |_, cx| {
            queue.update(cx, |q, cx| q.set_filter(filter, cx));
        })
        .picked(filter == now)
    });
    let label = (S::FILTERS.iter())
        .find(|(filter, _)| *filter == now)
        .map_or(Key::ModFilterActive, |(_, label)| *label);
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(Text::new(Key::ModShow).resolve())
        .child(
            div().debug_selector(|| "mod-filter".into()).child(
                Button::new("mod-filter", ButtonKind::Secondary, Text::new(label))
                    .small()
                    .caret()
                    .with_menu(items.collect()),
            ),
        )
        .into_any_element()
}
