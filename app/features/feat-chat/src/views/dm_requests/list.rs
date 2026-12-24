//! The rows of the Requests tab, each built while it is in view.

use gpui::{Context, IntoElement as _, List, ParentElement as _, Styled as _, Window, div};
use owncord_client::types::SessionId;
use owncord_ui::Theme;

use super::super::direct::DirectDock;

impl DirectDock {
    /// `session`'s requests, for a box that has a height.
    pub(super) fn requests_list(
        &self,
        session: SessionId,
        now: i64,
        window: &Window,
        cx: &Context<Self>,
    ) -> List {
        let requests = self.models.read(cx).requests.read(cx).rows(session);
        let list = &self.requests_ui.list;
        list.sync_focusable(requests.iter().map(|r| r.id).collect(), cx);
        list.follow_keyboard(window, cx);
        let me = cx.weak_entity();
        let rows = list.element(move |i, _, cx| {
            let gap = Theme::of(cx).space.s2;
            let row = me.update(cx, |dock, cx| {
                let requests = dock.models.read(cx).requests.read(cx).rows(session);
                let line = dock.request_line(session, requests.get(i)?, now, cx);
                Some(dock.request_row(i, &line, cx))
            });
            (div().w_full().px(gap).pb(gap))
                .children(row.ok().flatten())
                .into_any_element()
        });
        rows.size_full()
    }
}
