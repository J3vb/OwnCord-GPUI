//! Message history for revalidation (section 4.8). The session asks a
//! [`HistorySource`] for pages; production reads them over REST through the
//! pinned transport, tests serve them from the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::{AroundPage, MessagePage};
use owncord_proto::{ChannelId, MessageId};
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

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
}
