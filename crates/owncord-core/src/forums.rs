//! Forums (protocol.md "Forum posts"): a forum's tags and rules, what a
//! post row carries on top of its thread, the order of the post list, and
//! the posts sent and waiting for their answer.
//!
//! The order and the rules of a new post are those of J3vb/OwnCord
//! (AGPL-3.0): `Client/src/features/forums/{forumModel,NewPostDialog}.ts`.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::payloads::{
    ForumBlock, ForumPostCreate, MAX_POST_TAGS, PostInfo, WireForumTag, message_too_long,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId, TagId, UserId, WsErrorCode};
use owncord_text::{RichText, parse_cut};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::rows::clean_name;
use crate::threads::{ThreadRow, thread_name_is_valid};

/// How long a new post waits for its answer.
pub const POST_TIMEOUT: Duration = Duration::from_secs(20);

/// Most new posts remembered at once.
const MAX_POSTS: usize = 16;

/// How long an unanswered post keeps its id: within the day the server
/// remembers one.
const KEEP_ID_MS: u64 = 23 * 60 * 60 * 1000;

/// Most files on a post, as on any message.
const MAX_FILES: usize = 10;

/// One tag of a forum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForumTag {
    /// The tag.
    pub id: TagId,
    /// Its name.
    pub name: Arc<str>,
    /// A Unicode emoji or a custom `:shortcode:`.
    pub emoji: Option<Arc<str>>,
}

impl ForumTag {
    fn from_wire(t: &WireForumTag) -> Self {
        Self {
            id: t.id,
            name: clean_name(&t.name),
            emoji: t.emoji.as_deref().filter(|e| !e.is_empty()).map(clean_name),
        }
    }
}

/// A forum channel's tags and rules; its guidelines are its topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForumBoard {
    /// Its tags, in the admins' order.
    pub tags: Arc<[ForumTag]>,
    /// A new post needs a tag.
    pub require_tag: bool,
    /// Idle minutes a new post gets.
    pub auto_archive_minutes: u32,
}

impl ForumBoard {
    /// The board of a wire block.
    pub fn from_wire(b: &ForumBlock) -> Self {
        let mut tags: Vec<&WireForumTag> = b.tags.iter().collect();
        tags.sort_by_key(|t| (t.position, t.id));
        Self {
            tags: tags.into_iter().map(ForumTag::from_wire).collect(),
            require_tag: b.require_tag,
            auto_archive_minutes: b.default_auto_archive_minutes,
        }
    }

    /// Tag `id`, while the forum has it.
    pub fn tag(&self, id: TagId) -> Option<&ForumTag> {
        self.tags.iter().find(|t| t.id == id)
    }
}

/// The server cuts the preview of a post's opening message to this many
/// characters.
pub const POST_PREVIEW_CHARS: usize = 200;

/// A post's opening message, as the post list shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct Opening {
    /// The message.
    pub message: MessageId,
    /// Who wrote it, while known.
    pub author: Option<UserId>,
    /// The start of its text, parsed once.
    pub preview: Arc<RichText>,
    /// Deleted: no text.
    pub deleted: bool,
    /// It has files.
    pub has_files: bool,
}

impl fmt::Debug for Opening {
    /// Never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opening")
            .field("message", &self.message)
            .field("preview_len", &self.preview.text().len())
            .field("deleted", &self.deleted)
            .field("has_files", &self.has_files)
            .finish_non_exhaustive()
    }
}

/// What a forum post carries on top of its thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostRow {
    /// Its tags; one the forum no longer has is not shown.
    pub tags: Arc<[TagId]>,
    /// Its opening message; `None` once that is gone for good.
    pub opening: Option<Opening>,
}

impl PostRow {
    pub(crate) fn from_wire(p: &PostInfo) -> Self {
        Self {
            tags: p.tag_ids.as_slice().into(),
            opening: p.first_message.as_ref().map(|m| Opening {
                message: m.id,
                author: m.author_id,
                preview: Arc::new(parse_cut(&m.preview, POST_PREVIEW_CHARS)),
                deleted: m.deleted,
                has_files: m.has_attachments,
            }),
        }
    }
}

/// The order of a post list, newest first either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ForumSort {
    /// By the last message in the post.
    #[default]
    Activity,
    /// By when the post was made.
    Created,
}

/// Where a post stands in the list: the greater rank comes first. The same
/// order as the server's pages, so live posts and paged ones mix.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PostRank {
    at: Option<Arc<str>>,
    id: ChannelId,
}

impl PostRank {
    /// The rank of `row` under `sort`.
    pub fn of(row: &ThreadRow, sort: ForumSort) -> Self {
        let last = row.last_message_at.as_ref().unwrap_or(&row.created_at);
        Self {
            // Every server time reaches a row in one layout, so times
            // compare as text. An id only grows: it is the age of a post.
            at: (sort == ForumSort::Activity).then(|| Arc::clone(last)),
            id: row.id,
        }
    }
}

/// Whether `row` has one of `tags`; every post does when there are none.
pub fn has_a_tag(row: &ThreadRow, tags: &[TagId]) -> bool {
    tags.is_empty() || (row.post.as_ref()).is_some_and(|p| p.tags.iter().any(|t| tags.contains(t)))
}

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

    #[test]
    fn tags_come_in_the_admins_order() {
        let b: ForumBlock = serde_json::from_value(serde_json::json!({
            "tags": [{"id": 2, "name": "Bug", "position": 1, "emoji": ""},
                     {"id": 5, "name": "Idea", "position": 0, "emoji": "💡"}]
        }))
        .unwrap();
        let board = ForumBoard::from_wire(&b);
        let names: Vec<&str> = board.tags.iter().map(|t| &*t.name).collect();
        assert_eq!(names, ["Idea", "Bug"]);
        assert!(board.tag(TagId::new(2).unwrap()).unwrap().emoji.is_none());
    }
}
