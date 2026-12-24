//! Message search results (`docs/design.md` UI-09: results in the right
//! panel). A plain struct: the view starts a search, runs the request it is
//! handed on the client and gives the reply back; replies of an older
//! search are dropped. Hits are kept grouped by channel, each channel where
//! its first hit falls, the server's order inside it, as the current client
//! shows them.

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use owncord_client::types::{
    ChannelId, MessageId, SEARCH_PAGE, SearchFailure, SearchHit, SearchPage, SearchRequest,
    SearchSort,
};

pub use owncord_text::search::Preview;
use owncord_text::{RichText, replace_invites};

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

    /// Another number for each search: its words and a hit's text stay as
    /// they are under one.
    pub fn generation(&self) -> u64 {
        self.generation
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

    /// The first page's request, if a search was started.
    pub fn request(&self) -> Option<&SearchRequest> {
        self.request.as_ref()
    }

    /// Best-match order answers one page only: a full page with no cursor
    /// means more matched than were shown.
    pub fn too_broad(&self) -> bool {
        self.status == SearchStatus::Ready
            && self
                .request
                .as_ref()
                .is_some_and(|r| r.sort == SearchSort::Relevance)
            && self.next_before.is_none()
            && self.hits.len() >= SEARCH_PAGE as usize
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

/// The preview a result row shows for a hit's words ([`plain_line`]): cut to
/// a window around the first matched word.
pub fn hit_preview(line: &str, terms: &[String]) -> Preview {
    owncord_text::search::preview(line, terms)
}

/// What stands in a line of words for a part of a message that it does not
/// show.
#[derive(Debug, Clone, Copy)]
pub struct StandIns<'a> {
    /// For each spoiler.
    pub spoiler: &'a str,
    /// For a pasted invite; `None` shows it as it was sent.
    pub invite: Option<&'a str>,
}

impl<'a> From<&'a str> for StandIns<'a> {
    fn from(spoiler: &'a str) -> Self {
        let invite = None;
        Self { spoiler, invite }
    }
}

/// `content` (markup) as one line of words ([`one_plain_line`]).
pub fn plain_line(content: &str, words: StandIns<'_>) -> String {
    one_plain_line(&owncord_text::parse(content), words)
}

/// `rich` as one line of words: no markup, a space for a line break, and
/// `words` for what does not show. Mentions stay tokens.
pub fn one_plain_line(rich: &RichText, words: StandIns<'_>) -> String {
    // One line of words: a line break reads as a space.
    shown_words(rich, words)
        .chars()
        .map(|c| if breaks_line(c) { ' ' } else { c })
        .collect()
}

/// Whether `c` ends a line.
pub fn breaks_line(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// [`plain_line`] with the line breaks kept, and one between a heading, a
/// list item, a quote and what follows it.
pub fn plain_lines(content: &str, words: StandIns<'_>) -> String {
    shown_words(&owncord_text::parse(content), words)
}

fn shown_words(rich: &RichText, words: StandIns<'_>) -> String {
    let mut shown = String::new();
    let mut last = None;
    for block in rich.blocks() {
        if !shown.is_empty() && !shown.ends_with('\n') {
            shown.push('\n');
        }
        for run in rich.block_runs(block) {
            match run.spoiler {
                None => shown.push_str(rich.run_text(run)),
                Some(_) if last == run.spoiler => {}
                Some(_) => shown.push_str(words.spoiler),
            }
            last = run.spoiler.or(last);
        }
    }
    match words.invite {
        Some(word) => replace_invites(&shown, word).into_owned(),
        None => shown,
    }
}

/// When `hit` was sent, in `tz`; `None` when the server's time does not
/// parse.
pub fn hit_time(hit: &SearchHit, tz: &TimeZone) -> Option<DateTime> {
    let at: jiff::Timestamp = hit.timestamp.0.parse().ok()?;
    Some(tz.to_datetime(at))
}

/// A `key:value` filter in a query, shown as a chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterChip {
    /// The filter key, lower case.
    pub key: String,
    /// The value without quotes.
    pub value: String,
    /// The token's byte range in the query.
    pub range: Range<usize>,
}

/// The filters of `query` that have a value, in order. Tokens split as
/// [`owncord_text::search::highlight_terms`] splits them: a quoted value
/// runs to its closing quote.
pub fn filter_chips(query: &str) -> Vec<FilterChip> {
    let mut chips = Vec::new();
    let mut at = 0;
    while at < query.len() {
        let rest = query.get(at..).unwrap_or("");
        let skipped = rest.len() - rest.trim_start().len();
        let start = at + skipped;
        let rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let word_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let token = rest.get(..word_end).unwrap_or(rest);
        let filter = token
            .split_once(':')
            .filter(|(k, _)| !k.is_empty() && owncord_text::search::is_filter_key(k));
        let mut end = word_end;
        if let Some((key, value)) = filter {
            let value = if value.starts_with('"') {
                let open = key.len() + 2;
                end = rest
                    .get(open..)
                    .and_then(|after| after.find('"'))
                    .map_or(rest.len(), |close| open + close + 1);
                rest.get(open..end)
                    .unwrap_or("")
                    .trim_end_matches('"')
                    .to_owned()
            } else {
                value.to_owned()
            };
            if !value.is_empty() {
                chips.push(FilterChip {
                    key: key.to_ascii_lowercase(),
                    value,
                    range: start..start + end,
                });
            }
        }
        at = start + end;
    }
    chips
}

/// `query` without the filter `chip`, the words around it kept and joined
/// by one space.
pub fn remove_filter(query: &str, chip: &FilterChip) -> String {
    let before = query.get(..chip.range.start).unwrap_or("").trim_end();
    let after = query.get(chip.range.end..).unwrap_or("").trim_start();
    match (before.is_empty(), after.is_empty()) {
        (false, false) => format!("{before} {after}"),
        (false, true) => before.to_owned(),
        _ => after.to_owned(),
    }
}

#[cfg(test)]
mod tests;
