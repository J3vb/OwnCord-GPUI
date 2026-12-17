//! Message history for revalidation (section 4.8). The session asks a
//! [`HistorySource`] for pages; production reads them over REST through the
//! pinned transport, tests serve them from the fake server's store.

use std::sync::Arc;

use owncord_proto::ChannelId;
use owncord_proto::payloads::MessagePage;
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Largest page the server serves.
pub const PAGE_LIMIT: u32 = 100;

/// Cap for one history reply body (per-route cap, NET-3).
const HISTORY_BODY_CAP: u64 = 4 * 1024 * 1024;

/// Which page to fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryQuery {
    /// The newest page.
    Latest,
    /// Messages after this id, oldest first.
    After(owncord_proto::MessageId),
    /// Messages before this id, newest first (older history).
    Before(owncord_proto::MessageId),
}

/// Reads history pages.
pub trait HistorySource: Send + Sync + 'static {
    /// One page of `channel`.
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>>;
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
}
