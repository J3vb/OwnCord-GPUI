//! What moves many times a second on a server and shows only while that server
//! is on screen: unread counters, typing, threads and who is in which voice
//! channel. A window that read an entity for its last frame is drawn again by
//! each notify of it, whatever the observers decide (D-585), so these are
//! told of only when the screen may show the change. What is not told is
//! kept, and a server that comes on screen is drawn whole.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{ChannelId, Delta, DeltaKind, SessionId, ThreadRow};

use super::ViewModels;

impl ViewModels {
    /// Whether the window shows `session`'s server.
    pub(super) fn on_screen(&self, session: SessionId, cx: &App) -> bool {
        self.navigator.read(cx).session() == Some(session)
    }

    /// Applies `delta` to the unread counters and typing. Returns whether the
    /// screen may show what changed.
    pub(super) fn apply_activity(&self, delta: &Delta, cx: &mut App) -> bool {
        let session = delta.session_id;
        self.activity.update(cx, |a, _| a.apply(delta))
            && self.on_screen(session, cx)
            && match &delta.kind {
                DeltaKind::TypingChanged { channel, .. } => self.shows_typing(*channel, cx),
                _ => true,
            }
    }

    /// Whether anything names who types in `channel` of the server on screen:
    /// the line over its composer, or the DM's tab or row in the Direct panel.
    fn shows_typing(&self, channel: ChannelId, cx: &App) -> bool {
        let nav = self.navigator.read(cx);
        nav.main_channel() == Some(channel)
            || nav.open_dm() == Some(channel)
            || nav.dm_tabs().contains(&channel)
            || nav.direct_open()
    }

    /// Takes the threads of `session`.
    pub(super) fn set_threads(
        &self,
        session: SessionId,
        threads: &Arc<[Arc<ThreadRow>]>,
        cx: &mut App,
    ) {
        let shows = self.on_screen(session, cx);
        self.threads.update(cx, |t, cx| {
            t.set(session, Arc::clone(threads));
            if shows {
                cx.notify();
            }
        });
    }
}
