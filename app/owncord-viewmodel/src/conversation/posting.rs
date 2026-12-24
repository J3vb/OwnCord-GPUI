//! Why the viewer cannot post in a conversation: core's rule
//! (`owncord_core::posting`) over the state of the view models.

use gpui::App;
use owncord_client::types::{
    ChannelId, DmPeer, FailReason, PostingFacts, PostingLock, RowState, SessionId, WindowKey,
    WsErrorCode, posting_lock,
};

use crate::ViewModels;
use crate::conversation::window::WindowRow;

impl ViewModels {
    /// Why the viewer cannot post in `channel` of `session` at `now_ms`
    /// (Unix ms), or `None` when they may. A thread follows its parent.
    pub fn posting_lock(
        &self,
        session: SessionId,
        channel: ChannelId,
        now_ms: i64,
        cx: &App,
    ) -> Option<PostingLock> {
        let tree = self.tree_of(session, cx)?;
        if tree.session() != Some(session) {
            return None;
        }
        let parent = self.threads.read(cx).get(session, channel);
        let channel = parent.map_or(channel, |t| t.parent);
        let peer = self.dm_peer(session, channel, cx).map(|p| p.id);
        let blocks = self.blocks.read(cx);
        posting_lock(PostingFacts {
            channel: tree.channel(channel).map(|c| &**c),
            posts_elsewhere: tree.may_post_somewhere(),
            blocked_by_me: peer.is_some_and(|p| blocks.is_blocked(session, p)),
            dm_refused: peer.is_some() && self.last_send_refused(session, channel, cx),
            timeout_until_ms: self.timed_out_until(session, now_ms, cx),
            policies: &self.policies(session),
            now_ms,
        })
    }

    /// Why the server takes no `voice_join` from the viewer in `session` at
    /// `now_ms` (Unix ms), whatever the channel: a timeout or the new-member
    /// wait.
    pub fn joining_lock(&self, session: SessionId, now_ms: i64, cx: &App) -> Option<PostingLock> {
        let tree = self.tree_of(session, cx)?;
        posting_lock(PostingFacts {
            channel: None,
            posts_elsewhere: tree.may_post_somewhere(),
            blocked_by_me: false,
            dm_refused: false,
            timeout_until_ms: self.timed_out_until(session, now_ms, cx),
            policies: &self.policies(session),
            now_ms,
        })
    }

    /// The other person of the 1:1 DM `channel`.
    fn dm_peer<'a>(
        &self,
        session: SessionId,
        channel: ChannelId,
        cx: &'a App,
    ) -> Option<&'a DmPeer> {
        let row = &self.direct.read(cx).entry(session, channel)?.row;
        row.peers.first().filter(|_| !row.is_group)
    }

    /// Whether the newest message of `channel` is one the server refused
    /// with "forbidden", its answer for either side of a block. A message
    /// that arrived since, or the refused one sent again or dropped, ends it.
    /// Unsent messages may stand below newer ones, so the times decide.
    fn last_send_refused(&self, session: SessionId, channel: ChannelId, cx: &App) -> bool {
        let forbidden = RowState::Failed(FailReason::Refused(Some(WsErrorCode::Forbidden)));
        let Some(w) = self
            .open_window(WindowKey(channel))
            .map(|w| w.read(cx))
            .filter(|w| w.session() == Some(session))
        else {
            return false;
        };
        let Some(last) = w.rows().last().filter(|r| r.row.state == forbidden) else {
            return false;
        };
        // The server's times are whole seconds.
        let second = |r: &WindowRow| r.ms.map(|ms| ms.div_euclid(1000));
        let delivered = (w.rows().iter().rev()).find(|r| r.row.server_id().is_some());
        delivered.is_none_or(|d| second(d) <= second(last))
    }

    /// When the viewer's timeout on `session` ends (Unix ms), while one runs
    /// at `now_ms`.
    pub fn timed_out_until(&self, session: SessionId, now_ms: i64, cx: &App) -> Option<i64> {
        let me = self.servers.read(cx).user(session);
        (self.members_of(session, cx)?.timeouts().iter())
            .find(|t| Some(t.user) == me)
            .map(|t| t.expires_at_ms)
            .filter(|until| *until > now_ms)
    }
}
