//! Forum posts (protocol.md "Forum posts"): a new post, the posts sent and
//! waiting for their answer, and sending them again.
//!
//! The rules of a new post are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/NewPostDialog.ts`.

use crate::session::{Live, Task, random_bytes, thread_name_is_valid, write};
use owncord_proto::payloads::{
    ForumPostCreate, ForumPostCreateOk, MAX_POST_TAGS, message_too_long,
};
use owncord_proto::{ChannelId, ClientMessageId, RequestId, TagId, WsErrorCode};
use std::fmt;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

/// How long a new post waits for its answer.
pub const POST_TIMEOUT: Duration = Duration::from_secs(20);

/// Most new posts remembered at once.
const MAX_POSTS: usize = 16;

/// How long an unanswered post keeps its id: within the day the server
/// remembers one.
const KEEP_ID_MS: u64 = 23 * 60 * 60 * 1000;

/// Most files on a post, as on any message.
const MAX_FILES: usize = 10;

/// A post the user wrote.
#[derive(Clone, PartialEq, Eq)]
pub struct NewPost {
    /// The forum.
    pub channel: ChannelId,
    /// 1 to 100 characters.
    pub title: String,
    /// The opening message; may be empty with files.
    pub content: String,
    /// Upload ids of its files.
    pub files: Vec<String>,
    /// At most [`MAX_POST_TAGS`] tags of the forum.
    pub tags: Vec<TagId>,
}

impl NewPost {
    /// Whether the server would take its shape (what a forum requires on
    /// top is the caller's to check).
    pub fn is_valid(&self) -> bool {
        thread_name_is_valid(&self.title)
            && !(self.content.trim().is_empty() && self.files.is_empty())
            && !message_too_long(&self.content)
            && self.files.len() <= MAX_FILES
            && self.tags.len() <= MAX_POST_TAGS
    }

    fn frame(&self, id: ClientMessageId) -> ForumPostCreate {
        ForumPostCreate {
            channel_id: self.channel,
            name: self.title.trim().to_owned(),
            content: self.content.clone(),
            attachments: self.files.clone(),
            tag_ids: self.tags.clone(),
            client_message_id: id,
        }
    }
}

impl fmt::Debug for NewPost {
    /// Never the title or the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPost")
            .field("channel", &self.channel)
            .field("title_len", &self.title.len())
            .field("content_len", &self.content.len())
            .field("files", &self.files.len())
            .field("tags", &self.tags)
            .finish()
    }
}

/// What became of a new post. All but [`PostOutcome::Unconfirmed`] are
/// final; after that one a late [`PostOutcome::Created`] may still come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostOutcome {
    /// The server has it.
    Created {
        /// The post; `None` when the user can no longer see the forum.
        post: Option<ChannelId>,
        /// Upload ids of files it went out without.
        skipped: Vec<String>,
    },
    /// The server refused it with this code (`None`: one this build does
    /// not know).
    Refused {
        /// Why.
        code: Option<WsErrorCode>,
        /// When it may be tried again.
        retry_after: Option<Duration>,
    },
    /// No answer came. Sending the same post again makes no second one.
    Unconfirmed,
    /// Never sent: offline, the send queue full, or not a valid post.
    NotSent,
}

/// How a [`NewPost`] is answered.
pub type PostReply = mpsc::Sender<PostOutcome>;

struct Attempt {
    request: RequestId,
    id: ClientMessageId,
    post: NewPost,
    /// `None` once it was called unconfirmed.
    deadline: Option<Instant>,
    reply: PostReply,
}

impl Attempt {
    /// The receiver has room for every outcome of one attempt; one that is
    /// gone does not want them.
    fn tell(&self, outcome: PostOutcome) {
        let _ = self.reply.try_send(outcome);
    }
}

/// The new posts of one session without a final answer.
#[derive(Default)]
pub(crate) struct PendingPosts {
    attempts: Vec<Attempt>,
}

impl fmt::Debug for PendingPosts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingPosts")
            .field("attempts", &self.attempts.len())
            .finish()
    }
}

impl PendingPosts {
    /// The frame that sends `post`: under the id of an earlier try of the
    /// very same post that got no answer, else under `fresh`. `None` while
    /// that earlier try still waits, or with too many of them.
    pub(crate) fn frame(&self, post: &NewPost, fresh: ClientMessageId) -> Option<ForumPostCreate> {
        let same = self
            .attempts
            .iter()
            .find(|a| a.post == *post && fresh.millis().saturating_sub(a.id.millis()) < KEEP_ID_MS);
        match same {
            Some(a) if a.deadline.is_some() => None,
            Some(a) => Some(post.frame(a.id)),
            None => {
                let waiting = self.attempts.iter().filter(|a| a.deadline.is_some());
                (waiting.count() < MAX_POSTS).then(|| post.frame(fresh))
            }
        }
    }

    /// `post` went out as `request` under `id`.
    pub(crate) fn sent(
        &mut self,
        request: RequestId,
        id: ClientMessageId,
        post: NewPost,
        now: Instant,
        reply: PostReply,
    ) {
        self.attempts.retain(|a| a.id != id);
        if self.attempts.len() >= MAX_POSTS
            && let Some(old) = self.attempts.iter().position(|a| a.deadline.is_none())
        {
            self.attempts.remove(old);
        }
        self.attempts.push(Attempt {
            request,
            id,
            post,
            deadline: Some(now + POST_TIMEOUT),
            reply,
        });
    }

    /// The server has the post sent under `id` (or as `request`, when the
    /// answer names no id).
    pub(crate) fn created(
        &mut self,
        id: Option<ClientMessageId>,
        request: Option<RequestId>,
        post: Option<ChannelId>,
        skipped: Vec<String>,
    ) {
        let hit = self.attempts.iter().position(|a| match id {
            Some(id) => a.id == id,
            None => Some(a.request) == request,
        });
        if let Some(i) = hit {
            let attempt = self.attempts.remove(i);
            attempt.tell(PostOutcome::Created { post, skipped });
        }
    }

    /// An `error` answered `request`. Returns whether it was a new post.
    pub(crate) fn refused(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
        retry_after: Option<Duration>,
    ) -> bool {
        let Some(i) = self.attempts.iter().position(|a| a.request == request) else {
            return false;
        };
        let attempt = self.attempts.remove(i);
        attempt.tell(PostOutcome::Refused { code, retry_after });
        true
    }

    fn unconfirmed(&mut self, which: impl Fn(Instant) -> bool) {
        for a in &mut self.attempts {
            if a.deadline.is_some_and(&which) {
                a.deadline = None;
                a.tell(PostOutcome::Unconfirmed);
            }
        }
    }

    /// Posts past their deadline are unconfirmed.
    pub(crate) fn expire(&mut self, now: Instant) {
        self.unconfirmed(|d| d <= now);
    }

    /// The socket closed: no answer can come for what was written to it.
    pub(crate) fn connection_lost(&mut self) {
        self.unconfirmed(|_| true);
    }

    /// The earliest deadline.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.attempts.iter().filter_map(|a| a.deadline).min()
    }
}

impl Task {
    pub(in crate::session) fn create_post(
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
    pub(in crate::session) fn on_post_created(
        &mut self,
        request: Option<RequestId>,
        ok: ForumPostCreateOk,
    ) {
        if let Some(t) = &ok.thread {
            let d = self.domain.apply_thread_created(t);
            self.emit(d);
        }
        let post = ok.thread.map(|t| t.id);
        let skipped = ok.skipped_attachment_ids;
        (self.posts).created(ok.client_message_id, request, post, skipped);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The preview is the start of the opening message: a spoiler that the
    /// server's cut opens stays hidden.
    #[test]
    fn a_preview_hides_the_spoiler_it_cuts() {
        let shown = |text: &str| {
            let info: PostInfo = serde_json::from_value(serde_json::json!({
                "tag_ids": [],
                "first_message": {
                    "id": 5, "author_id": 2, "preview": text,
                    "deleted": false, "has_attachments": false
                }
            }))
            .unwrap();
            let opening = PostRow::from_wire(&info).opening.unwrap();
            opening.preview.one_line("(-)", |_| None)
        };
        let long = format!("so ||{}||", "a".repeat(300));
        let cut: String = long.chars().take(POST_PREVIEW_CHARS).collect();
        assert_eq!(shown(&cut), "so (-)");
        assert_eq!(shown("a || b"), "a || b");
    }

    fn rid(n: u8) -> RequestId {
        RequestId::from_random_bytes([n; 16])
    }

    fn cid(n: u8) -> ClientMessageId {
        ClientMessageId::new(1_797_984_000_000, [n; 16]).unwrap()
    }

    fn post(title: &str) -> NewPost {
        NewPost {
            channel: ChannelId::new(9).unwrap(),
            title: title.into(),
            content: "text".into(),
            files: Vec::new(),
            tags: Vec::new(),
        }
    }

    fn send(p: &mut PendingPosts, n: u8, what: &NewPost) -> mpsc::Receiver<PostOutcome> {
        let (tx, rx) = mpsc::channel(4);
        let id = p.frame(what, cid(n)).unwrap().client_message_id;
        p.sent(rid(n), id, what.clone(), Instant::now(), tx);
        rx
    }

    #[test]
    fn an_unanswered_post_is_sent_again_under_its_first_id() {
        let mut p = PendingPosts::default();
        let mut first = send(&mut p, 1, &post("a"));
        assert!(p.frame(&post("a"), cid(2)).is_none(), "it still waits");
        p.connection_lost();
        assert_eq!(first.try_recv(), Ok(PostOutcome::Unconfirmed));
        assert!(p.next_deadline().is_none());
        // Changed text is another post.
        assert_eq!(
            p.frame(&post("b"), cid(3)).unwrap().client_message_id,
            cid(3)
        );
        assert_eq!(
            p.frame(&post("a"), cid(3)).unwrap().client_message_id,
            cid(1)
        );
        let mut again = send(&mut p, 4, &post("a"));
        p.created(Some(cid(1)), Some(rid(4)), ChannelId::new(70), Vec::new());
        let created = PostOutcome::Created {
            post: ChannelId::new(70),
            skipped: Vec::new(),
        };
        assert_eq!(again.try_recv(), Ok(created));
        assert!(p.attempts.is_empty());
    }

    #[test]
    fn a_late_answer_still_reaches_the_writer() {
        let mut p = PendingPosts::default();
        let mut rx = send(&mut p, 1, &post("a"));
        p.expire(Instant::now() + POST_TIMEOUT);
        assert_eq!(rx.try_recv(), Ok(PostOutcome::Unconfirmed));
        // The user changed the text and sent that; the first one lands.
        let mut other = send(&mut p, 2, &post("b"));
        p.created(Some(cid(1)), None, ChannelId::new(70), Vec::new());
        assert!(matches!(rx.try_recv(), Ok(PostOutcome::Created { .. })));
        assert!(other.try_recv().is_err());
        assert!(p.refused(rid(2), Some(WsErrorCode::SlowMode), None));
        assert!(matches!(
            other.try_recv(),
            Ok(PostOutcome::Refused {
                code: Some(WsErrorCode::SlowMode),
                ..
            })
        ));
        assert!(!p.refused(rid(2), None, None));
    }

    #[test]
    fn a_post_needs_a_title_and_text_or_a_file() {
        assert!(post("a").is_valid());
        assert!(!post("  ").is_valid());
        assert!(!post(&"x".repeat(101)).is_valid());
        let mut p = post("a");
        p.content = " \n".into();
        assert!(!p.is_valid());
        p.files.push("f1".into());
        assert!(p.is_valid());
        p.tags = (1..=6).filter_map(TagId::new).collect();
        assert!(!p.is_valid());
    }
}
