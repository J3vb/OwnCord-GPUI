//! Message search over REST (`GET /api/v1/search`, OwnCord `docs/api.md`
//! "Search"). A search is one request and one reply: it is not session state
//! and sends no deltas. Production reads over the pinned transport; tests
//! serve the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::SearchPage;
use owncord_proto::{ChannelId, MessageId, RestErrorCode};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use url::form_urlencoded::byte_serialize;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Results per page (the server's default; at most 100).
pub const SEARCH_PAGE: u32 = 50;

/// Cap for one search reply body (per-route cap, NET-3).
const SEARCH_BODY_CAP: u64 = 2 * 1024 * 1024;

/// Result order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchSort {
    /// Best match first (among the newest 2,000 matches); one page only.
    #[default]
    Relevance,
    /// Newest first, paged with `before`.
    Recent,
}

/// One search request.
#[derive(Clone, PartialEq, Eq)]
pub struct SearchRequest {
    /// Words and `key:value` filters, as typed.
    pub query: String,
    /// Only this channel (and its threads and forum posts).
    pub channel: Option<ChannelId>,
    /// Result order.
    pub sort: SearchSort,
    /// With [`SearchSort::Recent`]: hits older than this id (the previous
    /// page's `next_before`).
    pub before: Option<MessageId>,
    /// Results per page.
    pub limit: u32,
    /// IANA time zone for the date filters' day boundaries; the server
    /// uses UTC without one.
    pub tz: Option<String>,
}

impl std::fmt::Debug for SearchRequest {
    /// The query's length only, never its words (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchRequest")
            .field("query_len", &self.query.len())
            .field("channel", &self.channel)
            .field("sort", &self.sort)
            .field("before", &self.before)
            .field("limit", &self.limit)
            .finish_non_exhaustive()
    }
}

impl SearchRequest {
    /// A first page of `query` over every readable channel, best match
    /// first, in the system time zone.
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            channel: None,
            sort: SearchSort::Relevance,
            before: None,
            limit: SEARCH_PAGE,
            tz: jiff::tz::TimeZone::system().iana_name().map(str::to_owned),
        }
    }

    /// The same search, one page further: newest first, before `cursor`.
    /// A query with filters and no words is newest first on the server
    /// whatever `sort` says, so every page after the first asks for that.
    #[must_use]
    pub fn next_page(&self, cursor: MessageId) -> Self {
        Self {
            sort: SearchSort::Recent,
            before: Some(cursor),
            ..self.clone()
        }
    }

    /// The server-relative path with its query string.
    pub fn path(&self) -> String {
        let mut path = format!("/api/v1/search?q={}", encode(&self.query));
        if let Some(c) = self.channel {
            path.push_str(&format!("&channel_id={c}"));
        }
        path.push_str(&format!("&limit={}", self.limit.clamp(1, 100)));
        // `before` is only valid newest first; the server refuses it
        // otherwise.
        match (self.sort, self.before) {
            (SearchSort::Recent, Some(b)) => path.push_str(&format!("&sort=recent&before={b}")),
            (SearchSort::Recent, None) => path.push_str("&sort=recent"),
            (SearchSort::Relevance, _) => {}
        }
        if let Some(tz) = &self.tz {
            path.push_str(&format!("&tz={}", encode(tz)));
        }
        path
    }
}

fn encode(s: &str) -> String {
    byte_serialize(s.as_bytes()).collect()
}

/// Why a search failed, as the results panel tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFailure {
    /// The server could not be reached or failed (5xx): try again.
    Network,
    /// Too many searches in a minute (30): wait, then try again.
    RateLimited,
    /// The query or a filter value is not valid (400).
    BadQuery,
    /// The channel cannot be searched (403, 404, or an NSFW channel not
    /// acknowledged).
    NotAllowed,
    /// Anything else (an unexpected reply).
    Other,
}

impl From<&ApiError> for SearchFailure {
    fn from(e: &ApiError) -> Self {
        match e {
            ApiError::Transport(TransportError::Http { status: 429, .. })
            | ApiError::Transport(TransportError::Http {
                api_code: Some(RestErrorCode::RateLimited),
                ..
            }) => Self::RateLimited,
            ApiError::Transport(TransportError::Http { status: 400, .. }) => Self::BadQuery,
            ApiError::Transport(TransportError::Http {
                status: 403 | 404, ..
            }) => Self::NotAllowed,
            e if e.is_retryable() => Self::Network,
            _ => Self::Other,
        }
    }
}

/// Runs searches.
pub trait SearchSource: Send + Sync + 'static {
    /// One page of results for `request`.
    fn search(&self, request: SearchRequest) -> BoxFuture<'static, Result<SearchPage, ApiError>>;
}

/// REST search over the pinned transport.
#[derive(Clone)]
pub struct RestSearch {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestSearch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestSearch").finish_non_exhaustive()
    }
}

impl RestSearch {
    /// Search on the server of `transport`, authorised by `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

impl SearchSource for RestSearch {
    fn search(&self, request: SearchRequest) -> BoxFuture<'static, Result<SearchPage, ApiError>> {
        let transport = Arc::clone(&self.transport);
        let token = self.token.clone();
        Box::pin(async move {
            let body = transport
                .get(&request.path(), Some(&token), Some(SEARCH_BODY_CAP))
                .await?;
            let text = std::str::from_utf8(&body).map_err(|_| ApiError::BadReply)?;
            owncord_proto::decode_json::<SearchPage>("search page", text)
                .map_err(|_| ApiError::BadReply)
        })
    }
}

/// No search (in-process servers that serve none): every request fails as
/// unreachable.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSearch;

impl SearchSource for NoSearch {
    fn search(&self, _: SearchRequest) -> BoxFuture<'static, Result<SearchPage, ApiError>> {
        Box::pin(async { Err(ApiError::Transport(TransportError::Closed)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(q: &str) -> SearchRequest {
        SearchRequest {
            tz: None,
            ..SearchRequest::new(q)
        }
    }

    #[test]
    fn the_query_is_encoded() {
        assert_eq!(
            req(r#"deploy from:"ann lee" & co #1"#).path(),
            "/api/v1/search?q=deploy+from%3A%22ann+lee%22+%26+co+%231&limit=50"
        );
    }

    #[test]
    fn scope_sort_cursor_and_zone() {
        let mut r = req("x");
        r.channel = ChannelId::new(5);
        r.tz = Some("Europe/Brussels".to_owned());
        assert_eq!(
            r.path(),
            "/api/v1/search?q=x&channel_id=5&limit=50&tz=Europe%2FBrussels"
        );
        let next = r.next_page(MessageId::new(900).unwrap());
        assert_eq!(
            next.path(),
            "/api/v1/search?q=x&channel_id=5&limit=50&sort=recent&before=900&tz=Europe%2FBrussels"
        );
    }

    #[test]
    fn before_is_never_sent_with_relevance() {
        let mut r = req("x");
        r.before = MessageId::new(3);
        assert!(!r.path().contains("before"));
        r.limit = 0;
        assert!(r.path().contains("limit=1"));
        r.limit = 500;
        assert!(r.path().contains("limit=100"));
    }

    #[test]
    fn debug_hides_the_words() {
        assert!(!format!("{:?}", req("secret plans")).contains("secret"));
    }

    #[test]
    fn failures_by_status() {
        let http =
            |status, api_code| ApiError::Transport(TransportError::Http { status, api_code });
        assert_eq!(
            SearchFailure::from(&http(429, None)),
            SearchFailure::RateLimited
        );
        assert_eq!(
            SearchFailure::from(&http(403, Some(RestErrorCode::RateLimited))),
            SearchFailure::RateLimited
        );
        assert_eq!(
            SearchFailure::from(&http(400, None)),
            SearchFailure::BadQuery
        );
        assert_eq!(
            SearchFailure::from(&http(403, None)),
            SearchFailure::NotAllowed
        );
        assert_eq!(
            SearchFailure::from(&http(404, None)),
            SearchFailure::NotAllowed
        );
        assert_eq!(
            SearchFailure::from(&http(503, None)),
            SearchFailure::Network
        );
        assert_eq!(
            SearchFailure::from(&ApiError::Transport(TransportError::Closed)),
            SearchFailure::Network
        );
        assert_eq!(
            SearchFailure::from(&ApiError::BadReply),
            SearchFailure::Other
        );
    }
}
