//! A queue drawn: its list and lines, the open item's side, the filter, and
//! what each tab adds to them.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::QueueState;
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, Theme};

use super::ModerationCenter;
use crate::center::queue::{Load, Queue, Said, Source};
use crate::parts::{button, hint_key, pill};

/// The width of the list.
const LIST: f32 = 280.;

impl ModerationCenter {
    /// The list and the open item of one tab.
    pub(super) fn queue<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        self.rows.begin();
        let list = self.list(queue, cx);
        let open = queue.read(cx).open_id().map(row_name);
        self.rows
            .end(open.map(|name| SharedString::from(name).into()).as_ref());
        let said = said(queue, cx);
        let pane = self.pane(queue, window, cx);
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .w(px(LIST))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .bg(t.colors.bg_secondary)
                    .border_r_1()
                    .border_color(t.colors.border)
                    .child(filter_menu(queue, cx))
                    .child(list),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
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
                            .p(t.space.s4)
                            .children(pane),
                    ),
            )
            .into_any_element()
    }

    fn list<S: Drafts>(&self, queue: &Entity<Queue<S>>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let q = queue.read(cx);
        let retry = || {
            let queue = queue.clone();
            button(
                "mod-list-retry",
                ButtonKind::Secondary,
                Key::ModRetry,
                None,
                false,
                Rc::new(move |_, cx| queue.update(cx, Queue::retry_list)),
            )
        };
        let note = div()
            .p(t.space.s3)
            .flex()
            .flex_col()
            .items_start()
            .gap(t.space.s2);
        let rows = match q.rows() {
            Load::Loading => return note.child(hint_key(Key::ModLoading, cx)).into_any_element(),
            Load::Failed => {
                return note
                    .child(hint_key(S::LIST_FAILED, cx))
                    .child(retry())
                    .into_any_element();
            }
            Load::Ready(rows) => rows,
        };
        let open = q.open_id();
        let lines: Vec<_> = rows
            .iter()
            .map(|row| self.line(queue, S::line(self, row, cx), open, cx))
            .collect();
        div()
            .id("mod-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(self.rows.scroll())
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.rows.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .when(q.stale(), |d| {
                d.child(
                    div()
                        .p(t.space.s3)
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(t.space.s2)
                        .child(hint_key(S::LIST_FAILED, cx))
                        .child(retry()),
                )
            })
            .when(lines.is_empty(), |d| {
                d.child(note.child(hint_key(S::LIST_EMPTY, cx)))
            })
            .children(lines)
            .into_any_element()
    }

    fn line<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        line: Line,
        open: Option<&str>,
        cx: &App,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = open == Some(line.id.as_str());
        let sel = row_name(&line.id);
        let handle = self.rows.row(SharedString::from(sel.clone()), cx);
        let (queue, id) = (queue.clone(), line.id.clone());
        let small = |text: SharedString, color| {
            div()
                .truncate()
                .text_size(t.text.xs)
                .text_color(color)
                .child(text)
        };
        let row = div().id(SharedString::from(sel.clone()));
        (handle.on(row, cx))
            .debug_selector(move || sel.clone())
            .px(t.space.s3)
            .py(t.space.s2)
            .border_b_1()
            .border_color(c.border)
            .cursor_pointer()
            .when(on, |d| {
                let bar = div().absolute().left_0().top_0().bottom_0().w(px(2.));
                d.bg(c.bg_active).child(bar.bg(c.accent))
            })
            .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(line.title),
                    )
                    .child(pill(line.state, cx)),
            )
            .children(line.who.map(|who| small(who, c.text_muted)))
            .child(small(line.time, c.text_muted))
            .on_click(move |_, _, cx| queue.update(cx, |q, cx| q.open(&id, cx)))
            .into_any_element()
    }

    /// What stands on the right.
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
            None => out.push(hint_key(S::PICK, cx)),
            Some(Load::Loading) => out.push(hint_key(Key::ModLoading, cx)),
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
                    out.push(hint_key(Key::ModOutsideList, cx));
                }
                out.extend(S::draw(self, window, cx));
            }
        }
        out
    }
}

/// The id of the row of item `id`.
pub(super) fn row_name(id: &str) -> String {
    format!("mod-row-{id}")
}

/// The words for the last answer. They stand over the open item and don't
/// scroll with it: the button that was pressed may be far down.
fn said<S: Drafts>(queue: &Entity<Queue<S>>, cx: &App) -> Option<AnyElement> {
    let t = *Theme::of(cx);
    let (key, good) = queue.read(cx).said().and_then(S::say)?;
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
        .child(Text::new(key).resolve());
    let around = div().flex_none().px(t.space.s4).pt(t.space.s4);
    Some(around.child(line).into_any_element())
}

/// A row of a list.
pub(crate) struct Line {
    pub(super) id: String,
    pub(super) title: SharedString,
    pub(super) who: Option<SharedString>,
    pub(super) state: QueueState,
    pub(super) time: SharedString,
}

/// What the screen needs of a tab beside its [`Source`].
pub(crate) trait Drafts: Source {
    const FILTERS: &'static [(Self::Filter, Key)];
    const LIST_FAILED: Key;
    const LIST_EMPTY: Key;
    const DETAIL_FAILED: Key;
    const PICK: Key;

    fn line(center: &ModerationCenter, row: &Self::Row, cx: &App) -> Line;
    /// The words for the last answer, and whether it is good news.
    fn say(said: &Said<Self>) -> Option<(Key, bool)>;
    /// The open item.
    fn draw(
        center: &ModerationCenter,
        window: &Window,
        cx: &mut Context<ModerationCenter>,
    ) -> Vec<AnyElement>;
    /// Another item is open: what was typed goes.
    fn forget(
        center: &mut ModerationCenter,
        window: &mut Window,
        cx: &mut Context<ModerationCenter>,
    );
    /// The open item was read: what was typed for it can be changed only
    /// while the user may send it.
    fn lock(center: &mut ModerationCenter, window: &mut Window, cx: &mut Context<ModerationCenter>);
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
        .px(t.space.s3)
        .py(t.space.s2)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .border_b_1()
        .border_color(t.colors.border)
        .child(hint_key(Key::ModShow, cx))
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
