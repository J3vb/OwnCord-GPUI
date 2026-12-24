//! What the reader has on screen: subscriptions, focus frames and read marks.

use crate::delta::WindowKey;
use crate::session::{
    Live, MAX_THREAD_FOCUS_WAIT, SubAction, Task, VisiblePanes, new_request_id, write,
};
use crate::state::ReadPanes;
use owncord_proto::payloads::{ChannelFocus, ErrorFrame, MarkRead, ThreadFocus};
use owncord_proto::{RequestId, WsErrorCode};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;

impl Task {
    // ----- subscriptions and history ---------------------------------------

    /// A `changed` result of the panes watch.
    pub(in crate::session) fn on_panes(
        &mut self,
        changed: Result<(), watch::error::RecvError>,
        live: Option<&Live>,
    ) {
        if changed.is_err() {
            self.panes_open = false;
            return;
        }
        let p = *self.panes.borrow_and_update();
        self.apply_panes(p, live);
    }

    pub(in crate::session) fn apply_panes(&mut self, panes: VisiblePanes, live: Option<&Live>) {
        self.shown_panes = panes;
        if panes.session_id.is_some_and(|s| s != self.id) {
            // Another server is on screen: this one keeps its subscriptions
            // but nothing of it is being read, and it holds no messages
            // (section 4.9).
            self.domain.close_windows();
            self.domain.leave_reading();
            self.read_nothing();
            return;
        }
        if panes.session_id == Some(self.id) && panes.main_channel.is_some() {
            self.last_main = panes.main_channel;
        }
        let panes = self.agreed_panes(panes);
        for a in self.subs.update(panes, live.is_some()) {
            self.sub_action(a, live);
        }
        let read = ReadPanes {
            reading: [
                panes.main_channel.filter(|_| panes.main_at_bottom),
                panes.open_dm.filter(|_| panes.dm_at_bottom),
                panes.thread.filter(|_| panes.thread_at_bottom),
            ]
            .map(|c| c.filter(|_| panes.window_focused)),
            live: [panes.main_channel, panes.thread, panes.open_dm],
        };
        let d = self.domain.set_read_panes(read);
        self.emit(d);
        if let Some(l) = live {
            self.send_marks(l);
        }
    }

    /// Another server is on screen: nothing is being read, and what is still
    /// subscribed to counts its own messages.
    pub(super) fn read_nothing(&mut self) {
        let p = self.subs.panes();
        let read = ReadPanes {
            reading: [None, None, None],
            live: [p.main_channel, p.thread, p.open_dm],
        };
        let d = self.domain.set_read_panes(read);
        self.emit(d);
    }

    /// Sends the `mark_read`s that are due.
    pub(in crate::session) fn send_marks(&mut self, live: &Live) {
        if self.marks_held {
            return;
        }
        for (channel_id, id) in self.domain.take_marks(Instant::now()) {
            let sent = write(
                live,
                Some(new_request_id()),
                &MarkRead {
                    channel_id,
                    message_id: Some(id),
                },
            );
            if !sent {
                self.domain.requeue_mark(channel_id, id);
            }
        }
    }

    pub(in crate::session) fn sub_action(&mut self, a: SubAction, live: Option<&Live>) {
        match a {
            SubAction::FocusChannel(c) => {
                if let Some(l) = live {
                    let _ = write(
                        l,
                        Some(new_request_id()),
                        &ChannelFocus {
                            channel_id: c,
                            read: false,
                        },
                    );
                    self.read_again_later(WindowKey(c));
                }
            }
            SubAction::FocusThread(t) => {
                self.thread_focus_at = None;
                if let Some(l) = live {
                    let id = new_request_id();
                    self.thread_focus_sent = Some(id);
                    let _ = write(l, Some(id), &ThreadFocus { thread_id: t });
                    if let Some(t) = t {
                        self.read_again_later(WindowKey(t));
                        if self.domain.lacks_post_data(t) {
                            self.read_thread(t, None);
                        }
                    }
                }
            }
            SubAction::MarkStale(w) => {
                let p = self.subs.panes();
                let visible: Vec<WindowKey> = [p.main_channel, p.thread, p.open_dm]
                    .into_iter()
                    .flatten()
                    .map(WindowKey)
                    .collect();
                let d = self.domain.mark_stale(w, &visible);
                self.emit(d);
            }
            SubAction::Revalidate { window, dm } => {
                self.domain.open_window(window, dm);
                // Paint from cache with a stale marker, then revalidate.
                let snap = self.domain.snapshot_with_edges(window, self.rev.next());
                self.emit(snap);
                if live.is_some() {
                    self.start_fetch(window);
                }
            }
        }
    }

    /// Whether `req` asked for the focus of the open thread, which the server
    /// refused.
    pub(in crate::session) fn thread_focus_refused(
        &mut self,
        req: RequestId,
        e: &ErrorFrame,
    ) -> bool {
        if self.thread_focus_sent != Some(req) {
            return false;
        }
        match e.code() {
            // Threads opened faster than the server allows: without the
            // focus the newest one gets no messages, so it asks again.
            Some(WsErrorCode::RateLimited) => {
                let wait = Duration::from_millis(e.retry_after_ms.unwrap_or(1_000));
                self.thread_focus_at = Some(Instant::now() + wait.min(MAX_THREAD_FOCUS_WAIT));
            }
            // Deleted while the connection was away: the read says so, and
            // the panel closes.
            Some(WsErrorCode::NotFound) => {
                if let Some(thread) = self.subs.panes().thread {
                    self.read_thread(thread, None);
                }
            }
            _ => {}
        }
        true
    }
}
