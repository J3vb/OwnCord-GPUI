//! Why the viewer cannot post in a conversation: core's rule
//! (`owncord_core::posting`) over the state of the view models.

use gpui::App;
use owncord_client::types::{ChannelId, PostingFacts, PostingLock, SessionId, posting_lock};

use crate::ViewModels;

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
        let tree = self.tree.read(cx);
        if tree.session() != Some(session) {
            return None;
        }
        let parent = self.threads.read(cx).get(session, channel);
        let channel = parent.map_or(channel, |t| t.parent);
        let me = self.servers.read(cx).user(session);
        let members = self.members.read(cx);
        let timeout = members
            .timeouts()
            .iter()
            .find(|t| members.session() == Some(session) && Some(t.user) == me);
        posting_lock(PostingFacts {
            channel: tree.channel(channel).map(|c| &**c),
            posts_elsewhere: tree.may_post_somewhere(),
            timeout_until_ms: timeout.map(|t| t.expires_at_ms),
            policies: &self.policies(session),
            now_ms,
        })
    }
}
