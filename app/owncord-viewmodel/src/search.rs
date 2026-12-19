//! Message search results (`docs/design.md` UI-09: results in the right
//! panel). A plain struct: the view starts a search, runs the request it is
//! handed on the client and gives the reply back; replies of an older
//! search are dropped. Hits are kept grouped by channel, each channel where
//! its first hit falls, the server's order inside it, as the current client
//! shows them.

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;
use std::time::Duration;

use owncord_client::types::{
    ChannelId, MessageId, SearchFailure, SearchHit, SearchPage, SearchRequest,
};

/// Wait after the last key press before searching.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);

/// Least time between two searches sent (the server allows 30 a minute).
pub const SEARCH_MIN_INTERVAL: Duration = Duration::from_millis(500);

/// Fewest characters (trimmed) a query needs before it is sent.
pub const MIN_QUERY_CHARS: usize = 2;

/// Whether `query` is long enough to search.
pub fn is_searchable(query: &str) -> bool {
    query.trim().chars().count() >= MIN_QUERY_CHARS
}

/// Where a search is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchStatus {
    /// No search.
    Idle,
    /// The first page is on its way.
    Loading,
    /// Hits (or none) are shown.
    Ready,
    /// A further page is on its way; the hits so far stay.
    LoadingMore,
    /// The first page failed.
    Failed(SearchFailure),
    /// A further page failed; the hits so far stay.
    MoreFailed(SearchFailure),
}

/// A request to run for the current search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTicket {
    generation: u64,
    /// What to send.
    pub request: SearchRequest,
}

/// One channel's run of hits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitGroup {
    /// The channel (a thread or forum post when `parent` is set).
    pub channel: ChannelId,
    /// The thread's parent channel.
    pub parent: Option<ChannelId>,
    /// The channel's name as the server gave it.
    pub name: String,
    /// Indexes into [`SearchResults::hits`].
    pub hits: Range<usize>,
}

/// The current search and its hits. `Debug` shows counts, never the
/// search words (LOG-1).
#[derive(Clone)]
pub struct SearchResults {
    generation: u64,
    request: Option<SearchRequest>,
    terms: Vec<String>,
    hits: Vec<SearchHit>,
    seen: HashSet<MessageId>,
    next_before: Option<MessageId>,
    status: SearchStatus,
}

impl fmt::Debug for SearchResults {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchResults")
            .field("generation", &self.generation)
            .field("request", &self.request)
            .field("terms", &self.terms.len())
            .field("hits", &self.hits.len())
            .field("next_before", &self.next_before)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl Default for SearchResults {
    fn default() -> Self {
        Self {
            generation: 0,
            request: None,
            terms: Vec::new(),
            hits: Vec::new(),
            seen: HashSet::new(),
            next_before: None,
            status: SearchStatus::Idle,
        }
    }
}

impl SearchResults {
    /// No search.
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a new search: the old hits go, and replies to older requests
    /// are dropped from now on.
    pub fn start(&mut self, request: SearchRequest) -> SearchTicket {
        self.generation = self.generation.wrapping_add(1);
        self.terms = owncord_text::search::highlight_terms(&request.query);
        self.hits.clear();
        self.seen.clear();
        self.next_before = None;
        self.status = SearchStatus::Loading;
        self.request = Some(request.clone());
        SearchTicket {
            generation: self.generation,
            request,
        }
    }

    /// Ends the search (the field was cleared or the panel closed).
    pub fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        *self = Self {
            generation: self.generation,
            ..Self::default()
        };
    }

    /// The next page, when there is one and nothing is on its way.
    pub fn load_more(&mut self) -> Option<SearchTicket> {
        if !matches!(
            self.status,
            SearchStatus::Ready | SearchStatus::MoreFailed(_)
        ) {
            return None;
        }
        let request = self.request.as_ref()?.next_page(self.next_before?);
        self.status = SearchStatus::LoadingMore;
        Some(SearchTicket {
            generation: self.generation,
            request,
        })
    }

    /// Tries a failed page again.
    pub fn retry(&mut self) -> Option<SearchTicket> {
        match self.status {
            SearchStatus::Failed(_) => {
                let request = self.request.clone()?;
                Some(self.start(request))
            }
            SearchStatus::MoreFailed(_) => self.load_more(),
            _ => None,
        }
    }

    /// Applies a reply. Returns whether it belonged to the current search.
    pub fn finish(
        &mut self,
        ticket: &SearchTicket,
        reply: Result<SearchPage, SearchFailure>,
    ) -> bool {
        if ticket.generation != self.generation
            || !matches!(
                self.status,
                SearchStatus::Loading | SearchStatus::LoadingMore
            )
        {
            return false;
        }
        let first = self.status == SearchStatus::Loading;
        match reply {
            Ok(page) => {
                for hit in page.results {
                    if self.seen.insert(hit.message_id) {
                        self.hits.push(hit);
                    }
                }
                regroup(&mut self.hits);
                // A cursor that does not move on would page forever.
                self.next_before = page
                    .next_before
                    .filter(|n| ticket.request.before.is_none_or(|b| n.get() < b.get()));
                self.status = SearchStatus::Ready;
            }
            Err(f) if first => self.status = SearchStatus::Failed(f),
            Err(f) => self.status = SearchStatus::MoreFailed(f),
        }
        true
    }

    /// Where the search is.
    pub fn status(&self) -> SearchStatus {
        self.status
    }

    /// The current search's query, if any.
    pub fn query(&self) -> Option<&str> {
        self.request.as_ref().map(|r| r.query.as_str())
    }

    /// The words to highlight in each hit.
    pub fn terms(&self) -> &[String] {
        &self.terms
    }

    /// The hits, grouped by channel.
    pub fn hits(&self) -> &[SearchHit] {
        &self.hits
    }

    /// Whether a further page exists.
    pub fn has_more(&self) -> bool {
        self.next_before.is_some()
    }

    /// The hits' channel groups, in order.
    pub fn groups(&self) -> Vec<HitGroup> {
        let mut groups: Vec<HitGroup> = Vec::new();
        for (i, hit) in self.hits.iter().enumerate() {
            match groups.last_mut() {
                Some(g) if g.channel == hit.channel_id => g.hits.end = i + 1,
                _ => groups.push(HitGroup {
                    channel: hit.channel_id,
                    parent: hit.thread_parent_id,
                    name: hit.channel_name.clone(),
                    hits: i..i + 1,
                }),
            }
        }
        groups
    }
}

/// Orders `hits` by channel, each channel where its first hit falls; stable,
/// so hits already grouped keep their order.
fn regroup(hits: &mut [SearchHit]) {
    let mut first: Vec<ChannelId> = Vec::new();
    for h in hits.iter() {
        if !first.contains(&h.channel_id) {
            first.push(h.channel_id);
        }
    }
    hits.sort_by_key(|h| first.iter().position(|c| *c == h.channel_id));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(id: i64, channel: i64) -> serde_json::Value {
        serde_json::json!({
            "message_id": id, "channel_id": channel, "channel_name": format!("c{channel}"),
            "user": {"id": 1, "username": "u"}, "content": "x",
            "timestamp": "2026-03-14T10:30:00Z"
        })
    }

    fn page(hits: &[(i64, i64)], next: Option<i64>) -> SearchPage {
        let results: Vec<_> = hits.iter().map(|(i, c)| hit(*i, *c)).collect();
        serde_json::from_value(serde_json::json!({"results": results, "next_before": next}))
            .unwrap()
    }

    fn req(q: &str) -> SearchRequest {
        SearchRequest {
            tz: None,
            ..SearchRequest::new(q)
        }
    }

    fn ids(r: &SearchResults) -> Vec<i64> {
        r.hits().iter().map(|h| h.message_id.get()).collect()
    }

    #[test]
    fn debug_never_shows_the_search_words() {
        let mut r = SearchResults::new();
        drop(r.start(req("secret plans")));
        let text = format!("{r:?}");
        assert!(
            !text.contains("secret") && !text.contains("plans"),
            "{text}"
        );
    }

    #[test]
    fn hits_group_by_channel_and_pages_merge_into_their_groups() {
        let mut r = SearchResults::new();
        let t = r.start(req("deploy from:alex"));
        assert_eq!(r.terms(), ["deploy"]);
        assert!(r.finish(&t, Ok(page(&[(9, 1), (8, 2), (7, 1)], Some(7)))));
        assert_eq!(ids(&r), [9, 7, 8]);
        let more = r.load_more().unwrap();
        assert_eq!(more.request.before.map(MessageId::get), Some(7));
        assert!(r.load_more().is_none(), "one page at a time");
        assert!(r.finish(&more, Ok(page(&[(7, 1), (6, 2), (5, 3)], None))));
        assert_eq!(ids(&r), [9, 7, 8, 6, 5], "the repeated hit is dropped");
        let groups = r.groups();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[1].hits, 2..4);
        assert_eq!(groups[2].name, "c3");
        assert!(!r.has_more());
        assert!(r.load_more().is_none());
    }

    /// Edge case 1: typing on starts a newer search before the older one's
    /// reply lands; the late reply is dropped, and so is one after clearing.
    #[test]
    fn a_reply_to_an_older_search_is_dropped() {
        let mut r = SearchResults::new();
        let old = r.start(req("one"));
        let new = r.start(req("two"));
        assert!(!r.finish(&old, Ok(page(&[(1, 1)], None))));
        assert_eq!(r.status(), SearchStatus::Loading);
        assert!(r.finish(&new, Ok(page(&[(2, 1)], None))));
        assert_eq!(ids(&r), [2]);
        r.clear();
        assert!(!r.finish(&new, Ok(page(&[(3, 1)], None))));
        assert_eq!(r.status(), SearchStatus::Idle);
        assert!(r.hits().is_empty());
    }

    #[test]
    fn failures_keep_what_was_shown_and_retry() {
        let mut r = SearchResults::new();
        let t = r.start(req("x"));
        assert!(r.finish(&t, Err(SearchFailure::RateLimited)));
        assert_eq!(r.status(), SearchStatus::Failed(SearchFailure::RateLimited));
        let t = r.retry().unwrap();
        assert!(r.finish(&t, Ok(page(&[(5, 1)], Some(5)))));
        let more = r.load_more().unwrap();
        assert!(r.finish(&more, Err(SearchFailure::Network)));
        assert_eq!(r.status(), SearchStatus::MoreFailed(SearchFailure::Network));
        assert_eq!(ids(&r), [5]);
        let again = r.retry().unwrap();
        assert_eq!(again.request.before.map(MessageId::get), Some(5));
        assert!(r.finish(&again, Ok(page(&[(4, 1)], None))));
        assert_eq!(ids(&r), [5, 4]);
    }

    #[test]
    fn a_cursor_that_does_not_move_ends_paging() {
        let mut r = SearchResults::new();
        let t = r.start(req("x"));
        r.finish(&t, Ok(page(&[(5, 1)], Some(5))));
        let more = r.load_more().unwrap();
        r.finish(&more, Ok(page(&[], Some(5))));
        assert!(!r.has_more());
    }

    #[test]
    fn short_queries_wait() {
        assert!(!is_searchable(" a "));
        assert!(is_searchable("ab"));
        assert!(is_searchable("日本"));
    }
}
