//! The session side of a new forum post (see [`crate::forums`]).

use owncord_proto::payloads::ForumPostCreateOk;
use owncord_proto::{ClientMessageId, RequestId};
use tokio::time::Instant;

use super::handle::random_bytes;
use super::{Live, Task, write};
use crate::forums::{NewPost, PostOutcome, PostReply};

impl Task {
    pub(super) fn create_post(
        &mut self,
        live: Option<&Live>,
        request: RequestId,
        post: NewPost,
        reply: PostReply,
    ) {
        let frame = live.filter(|_| post.is_valid()).and_then(|live| {
            let fresh = ClientMessageId::new(self.server_now_ms(), random_bytes())?;
            let frame = self.posts.frame(&post, fresh)?;
            write(live, Some(request), &frame).then_some(frame)
        });
        match frame {
            Some(f) => {
                let id = f.client_message_id;
                (self.posts).sent(request, id, post, Instant::now(), reply);
            }
            None => {
                let _ = reply.try_send(PostOutcome::NotSent);
            }
        }
    }

    /// `forum_post_create_ok`: the post is known before the writer hears of
    /// it.
    pub(super) fn on_post_created(&mut self, request: Option<RequestId>, ok: ForumPostCreateOk) {
        if let Some(t) = &ok.thread {
            let d = self.domain.apply_thread_created(t);
            self.emit(d);
        }
        let post = ok.thread.map(|t| t.id);
        let skipped = ok.skipped_attachment_ids;
        (self.posts).created(ok.client_message_id, request, post, skipped);
    }
}
