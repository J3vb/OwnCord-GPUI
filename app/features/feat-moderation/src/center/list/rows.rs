//! The list of the open tab: its rows, or the words that stand for them.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div,
};
use owncord_ui::{ButtonKind, Key, Theme};

use super::{Drafts, ModerationCenter};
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
        let q = queue.read(cx);
        let rows = match q.rows() {
            Load::Loading => return said(Key::ModLoading, None, cx),
            Load::Failed => return list_failed(queue, cx),
            Load::Ready(rows) => rows,
        };
        // The word that the list is an old one is a row above the others.
        let stale = q.stale().then_some(None);
        let ids = rows.iter().map(|row| Some(S::id(row).to_owned()));
        let ids: Vec<_> = stale.into_iter().chain(ids).collect();
        let above = usize::from(q.stale());
        let list = div().id("mod-list").flex_1().min_h_0();
        if rows.is_empty() {
            let failed = q.stale().then(|| list_failed(queue, cx));
            let list = list.overflow_y_scroll().children(failed);
            return (list.child(said(S::LIST_EMPTY, None, cx))).into_any_element();
        }
        self.rows.sync_focusable(ids, cx);
        self.rows.follow_keyboard(window, cx);
        let (me, queue) = (cx.weak_entity(), queue.clone());
        let lines = self.rows.element(move |ix, _, cx| {
            let Some(ix) = ix.checked_sub(above) else {
                return list_failed(&queue, cx);
            };
            let line = me.upgrade().and_then(|me| {
                let q = queue.read(cx);
                let line = S::line(me.read(cx), q.rows().ready()?.get(ix)?, cx);
                Some(me.read(cx).line(&queue, line, q.open_id(), cx))
            });
            div().w_full().children(line).into_any_element()
        });
        list.child(lines.size_full()).into_any_element()
    }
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
