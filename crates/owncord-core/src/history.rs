//! Message history for revalidation (section 4.8). The session asks a
//! [`HistorySource`] for pages; production reads them over REST through the
//! pinned transport, tests serve them from the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::{AroundPage, MessagePage, ReactionUsers, ThreadInfo, ThreadPage};
use owncord_proto::{ChannelId, MessageId, TagId};
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;
use crate::forums::ForumSort;

/// Largest page the server serves.
pub const PAGE_LIMIT: u32 = 100;

/// Cap for one history reply body (per-route cap, NET-3).
const HISTORY_BODY_CAP: u64 = 4 * 1024 * 1024;

/// Cap for a pin or unpin reply body.
const PIN_BODY_CAP: u64 = 64 * 1024;

/// Size of a window read around one message (half before it, the rest
/// after; the server's largest).
pub const AROUND_LIMIT: u32 = 100;

/// Which page to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryQuery {
    /// The newest page.
    Latest,
    /// Messages after this id, oldest first.
    After(owncord_proto::MessageId),
    /// Messages before this id, newest first (older history).
    Before(owncord_proto::MessageId),
    /// One message, read again (its reactions changed while a page that
    /// brought it was in flight). The page holds it unless it was deleted.
    Message(owncord_proto::MessageId),
}

/// Reads history pages, and the channel pins kept over REST.
pub trait HistorySource: Send + Sync + 'static {
    /// One page of `channel`.
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>>;

    /// Pins (`true`) or unpins `message` in `channel`
    /// (`POST`/`DELETE /api/v1/channels/{id}/pins/{messageId}`). The new
    /// state also reaches every reader as `chat_pinned`.
    fn set_pinned(
        &self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let _ = (channel, message, pinned);
        Box::pin(async { Err(ApiError::BadReply) })
    }

    /// The pins of `channel`, most recently pinned first
    /// (`GET /api/v1/channels/{id}/pins`).
    fn pins(&self, channel: ChannelId) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let _ = channel;
        Box::pin(async { Err(ApiError::BadReply) })
    }

    /// The history of `channel` centred on `message` (jump to a message).
    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>>;

    /// Who reacted to `message` with `emoji`, oldest first, at most 100
    /// (`GET /api/v1/channels/{id}/messages/{messageId}/reactions/{emoji}/users`).
    fn reaction_users(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> BoxFuture<'static, Result<ReactionUsers, ApiError>> {
        let _ = (channel, message, emoji);
        Box::pin(async { Err(ApiError::BadReply) })
    }

    /// One page of `channel`'s threads, newest activity first
    /// (`GET /api/v1/channels/{id}/threads`).
    fn threads(
        &self,
        channel: ChannelId,
        query: ThreadQuery,
    ) -> BoxFuture<'static, Result<ThreadPage, ApiError>> {
        let _ = (channel, query);
        Box::pin(async { Err(ApiError::BadReply) })
    }

    /// One thread by id (`GET /api/v1/threads/{id}`).
    fn thread(&self, id: ChannelId) -> BoxFuture<'static, Result<ThreadInfo, ApiError>> {
        let _ = id;
        Box::pin(async { Err(ApiError::BadReply) })
    }
}

/// Which page of a channel's threads to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadQuery {
    /// Archived threads instead of open ones.
    pub archived: bool,
    /// The previous page's `next_before`; `None` for the first page.
    pub before: Option<String>,
    /// The order.
    pub sort: ForumSort,
    /// Only posts with one of these tags of the forum; every one when empty.
    pub tags: Vec<TagId>,
    /// Threads per page; `None` leaves it to the server.
    pub limit: Option<u32>,
}

impl ThreadQuery {
    /// The query string.
    fn to_query(&self) -> String {
        let mut q = format!("archived={}", u8::from(self.archived));
        if self.sort == ForumSort::Created {
            q.push_str("&sort=created");
        }
        if let Some(n) = self.limit {
            q.push_str(&format!("&limit={n}"));
        }
        for tag in &self.tags {
            q.push_str(&format!("&tag={tag}"));
        }
        if let Some(b) = self.before.as_deref().filter(|b| !b.is_empty()) {
            q.push_str("&before=");
            q.push_str(&path_encode(b));
        }
        q
    }
}

/// `s` as one segment of a URL's path: everything but the unreserved
/// characters is percent-encoded.
pub fn path_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The path of [`HistorySource::reaction_users`]; the emoji is one path
/// segment.
fn reaction_users_path(channel: ChannelId, message: MessageId, emoji: &str) -> String {
    format!(
        "/api/v1/channels/{channel}/messages/{message}/reactions/{}/users",
        path_encode(emoji)
    )
}

/// REST history over the pinned transport (`GET /api/v1/channels/{id}/messages`).
#[derive(Clone)]
pub struct RestHistory {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestHistory").finish_non_exhaustive()
    }
}

impl RestHistory {
    /// History for the server of `transport`, authorised by `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

impl HistorySource for RestHistory {
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = match query {
            HistoryQuery::Latest => {
                format!("/api/v1/channels/{channel}/messages?limit={PAGE_LIMIT}")
            }
            HistoryQuery::After(id) => {
                format!("/api/v1/channels/{channel}/messages?after={id}&limit={PAGE_LIMIT}")
            }
            HistoryQuery::Before(id) => {
                format!("/api/v1/channels/{channel}/messages?before={id}&limit={PAGE_LIMIT}")
            }
            HistoryQuery::Message(id) => {
                let after = id.get().saturating_add(1);
                format!("/api/v1/channels/{channel}/messages?before={after}&limit=1")
            }
        };
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(HISTORY_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<MessagePage>("message page", text)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn set_pinned(
        &self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = format!("/api/v1/channels/{channel}/pins/{message}");
        Box::pin(async move {
            if pinned {
                transport
                    .post_json(
                        &path,
                        &serde_json::Map::new(),
                        Some(&token),
                        Some(PIN_BODY_CAP),
                    )
                    .await?;
            } else {
                transport
                    .delete(&path, Some(&token), Some(PIN_BODY_CAP))
                    .await?;
            }
            Ok(())
        })
    }

    fn pins(&self, channel: ChannelId) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = format!("/api/v1/channels/{channel}/pins");
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(HISTORY_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<MessagePage>("pins", text).map_err(|_| ApiError::BadReply)
        })
    }

    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path =
            format!("/api/v1/channels/{channel}/messages/around/{message}?limit={AROUND_LIMIT}");
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(HISTORY_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<AroundPage>("around page", text)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn reaction_users(
        &self,
        channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> BoxFuture<'static, Result<ReactionUsers, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = reaction_users_path(channel, message, emoji);
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(PIN_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<ReactionUsers>("reaction_users", text)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn threads(
        &self,
        channel: ChannelId,
        query: ThreadQuery,
    ) -> BoxFuture<'static, Result<ThreadPage, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = format!("/api/v1/channels/{channel}/threads?{}", query.to_query());
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(HISTORY_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<ThreadPage>("threads", text)
                .map_err(|_| ApiError::BadReply)
        })
    }

    fn thread(&self, id: ChannelId) -> BoxFuture<'static, Result<ThreadInfo, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        let path = format!("/api/v1/threads/{id}");
        Box::pin(async move {
            let body = transport
                .get(&path, Some(&token), Some(PIN_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<ThreadInfo>("thread", text).map_err(|_| ApiError::BadReply)
        })
    }
}

#[cfg(test)]
mod thread_query_tests {
    use super::*;

    #[test]
    fn the_cursor_is_encoded() {
        let q = ThreadQuery {
            archived: true,
            before: Some("2026-12-19T10:00:00Z|91".into()),
            ..ThreadQuery::default()
        };
        assert_eq!(
            q.to_query(),
            "archived=1&before=2026-12-19T10%3A00%3A00Z%7C91"
        );
        assert_eq!(ThreadQuery::default().to_query(), "archived=0");
        let posts = ThreadQuery {
            sort: ForumSort::Created,
            tags: [3, 7].into_iter().filter_map(TagId::new).collect(),
            limit: Some(25),
            ..ThreadQuery::default()
        };
        assert_eq!(
            posts.to_query(),
            "archived=0&sort=created&limit=25&tag=3&tag=7"
        );
    }

    #[test]
    fn the_reaction_emoji_is_one_path_segment() {
        let (c, m) = (ChannelId::new(3).unwrap(), MessageId::new(9).unwrap());
        assert_eq!(
            reaction_users_path(c, m, "👍"),
            "/api/v1/channels/3/messages/9/reactions/%F0%9F%91%8D/users"
        );
        assert_eq!(
            reaction_users_path(c, m, "a/b?c"),
            "/api/v1/channels/3/messages/9/reactions/a%2Fb%3Fc/users"
        );
    }
}
