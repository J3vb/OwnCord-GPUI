//! The list of the open tab: its rows, or the words that stand for them.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use owncord_ui::{ButtonKind, Key, Theme};

use super::{Drafts, LIST_SHARE, ModerationCenter, ROW, STALE, row_name};
use crate::center::queue::{Load, Queue};
use crate::parts::{button, hint_key};

impl ModerationCenter {
    /// The list of a tab, each row built while it is in view.
    pub(super) fn list<S: Drafts>(
        &self,
        queue: &Entity<Queue<S>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.keys.begin_in(self.rows.list());
        let q = queue.read(cx);
        let rows = match q.rows() {
            Load::Loading => return said(S::LIST_LOADING, None, cx),
            Load::Failed => return list_failed(queue, cx),
            Load::Ready(rows) => rows,
        };
        // The word that the list is an old one is a row above the others.
        let stale = q.stale().then_some(None);
        let ids = rows.iter().map(|row| Some(S::id(row).to_owned()));
        let ids: Vec<_> = stale.into_iter().chain(ids).collect();
        for (ix, id) in ids.iter().enumerate() {
            if let Some(id) = id {
                self.keys.row_in(ix, key(id), cx);
            }
        }
        self.keys.end(q.open_id().map(key).as_ref());
        let above = usize::from(q.stale());
        if rows.is_empty() {
            let failed = q.stale().then(|| list_failed(queue, cx));
            return div().flex_none().children(failed).into_any_element();
        }
        let stale = if q.stale() { STALE } else { 0. };
        #[expect(clippy::cast_precision_loss, reason = "a short list")]
        let full = px(rows.len() as f32 * ROW + stale);
        let height = full.min(owncord_ui::room(window).height * LIST_SHARE);
        let list = div().id("mod-list").flex_none().h(height);
        self.rows.sync_focusable(ids, cx);
        let (me, queue) = (cx.weak_entity(), queue.clone());
        let lines = self.rows.element(move |ix, _, cx| {
            let Some(at) = ix.checked_sub(above) else {
                return list_failed(&queue, cx);
            };
            let line = me.upgrade().and_then(|me| {
                let q = queue.read(cx);
                let line = S::line(me.read(cx), q.rows().ready()?.get(at)?, cx);
                Some(me.read(cx).line(ix, &queue, line, q.open_id(), cx))
            });
            div().w_full().children(line).into_any_element()
        });
        (list.on_key_down(cx.listener(|this, ev, window, cx| {
            if this.keys.on_key(ev, window, cx) {
                cx.stop_propagation();
            }
        })))
        .child(lines.size_full())
        .child(self.keys.entry())
        .into_any_element()
    }
}

/// What the row of item `id` goes by.
pub(in crate::center) fn key(id: &str) -> ElementId {
    SharedString::from(row_name(id)).into()
}

/// Words in place of rows, and what may be done about them.
fn said(key: Key, retry: Option<AnyElement>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .p(t.space.s3)
        .flex()
        .flex_col()
        .items_start()
        .gap(t.space.s2)
        .child(hint_key(key, cx))
        .children(retry)
        .into_any_element()
}

fn list_failed<S: Drafts>(queue: &Entity<Queue<S>>, cx: &App) -> AnyElement {
    let queue = queue.clone();
    let retry = button(
        "mod-list-retry",
        ButtonKind::Secondary,
        Key::ModRetry,
        None,
        false,
        Rc::new(move |_, cx| queue.update(cx, Queue::retry_list)),
    );
    said(S::LIST_FAILED, Some(retry), cx)
}
