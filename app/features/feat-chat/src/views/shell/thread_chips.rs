//! What the shell does when the threads of the server on screen change: the
//! messages with a changed thread chip are measured again, and a thread that
//! was waited for opens.

use gpui::{Context, Entity, Subscription};
use owncord_client::types::WindowKey;
use owncord_viewmodel::Revision;
use owncord_viewmodel::ThreadList;

use super::ServerShell;

impl ServerShell {
    pub(super) fn follow_threads(
        threads: &Entity<ThreadList>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        let mut seen = Revision::default();
        cx.observe(threads, move |this, threads, cx| {
            this.remeasure_thread_starters(seen, cx);
            if let Some(session) = this.session(cx) {
                seen = threads.read(cx).rev(session);
            }
            this.remeasure_on_new_names(cx);
            this.open_pending_thread(cx);
            this.open_pending_hit(cx);
        })
    }

    /// The starter rows of the open channel draw a thread chip (UI-31)
    /// whose lines follow the thread: measures those again whose chip
    /// changed after `seen`.
    fn remeasure_thread_starters(&mut self, seen: Revision, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let m = self.models.read(cx);
        let threads = m.threads.read(cx);
        let changed = |thread| threads.chip_rev(open.session, thread) > seen;
        let keys: Vec<_> = m
            .open_window(WindowKey(open.channel))
            .map(|w| {
                (w.read(cx).rows().iter())
                    .filter(|r| r.row.thread.is_some_and(changed))
                    .map(|r| r.row.key)
                    .collect()
            })
            .unwrap_or_default();
        let list = open.list.clone();
        list.update(cx, |l, cx| {
            for key in keys {
                l.remeasure_key(key, cx);
            }
        });
    }
}
