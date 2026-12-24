//! Message search over the stored messages.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, SearchRequest, SearchSort, SearchSource};
use owncord_proto::payloads::SearchPage;
use serde_json::{Value, json};

use super::{FakeServer, State, rows};

impl FakeServer {
    /// Message search over the store (see [`FakeSearch`]).
    pub fn search(&self) -> Arc<dyn SearchSource> {
        Arc::new(FakeSearch {
            server: self.clone(),
        })
    }

    /// The path of every search request so far.
    pub fn searches(&self) -> Vec<String> {
        self.lock().searches.clone()
    }
}

/// Search over the fake's store, simpler than the server's: every word (any
/// case) must be in the text, `from:` names the author's username and
/// `in:` the channel's name; other filters are ignored. Hits are newest
/// first in either order; `next_before` follows the server (none for
/// relevance with words).
#[derive(Debug)]
pub struct FakeSearch {
    server: FakeServer,
}

impl SearchSource for FakeSearch {
    fn search(&self, request: SearchRequest) -> BoxFuture<'static, Result<SearchPage, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let reply = {
                let mut st = server.lock();
                st.searches.push(request.path());
                if let Some(status) = st.script.search_status.take() {
                    return Err(ApiError::Transport(
                        owncord_transport::TransportError::Http {
                            status,
                            api_code: None,
                        },
                    ));
                }
                st.search(&request)
            };
            server.reply("GET search", reply)
        })
    }
}

impl State {
    fn search(&self, request: &SearchRequest) -> Value {
        let (mut words, mut from, mut inside) = (Vec::new(), Vec::new(), Vec::new());
        let mut rest = request.query.as_str();
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                break;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let (mut token, mut after) = rest.split_at(end);
            // A quoted filter value runs to its closing quote or the end.
            if let Some((k, v)) = token.split_once(':')
                && v.starts_with('"')
            {
                let open = k.len() + 2;
                let close = rest[open..].find('"').map_or(rest.len(), |c| open + c + 1);
                (token, after) = rest.split_at(close);
            }
            rest = after;
            let filter = token
                .split_once(':')
                .map(|(k, v)| (k, v.trim_matches('"').to_lowercase()));
            match filter {
                Some((_, v)) if v.is_empty() => {}
                Some((k, v)) if k.eq_ignore_ascii_case("from") => {
                    from.push(v.trim_start_matches('@').to_owned());
                }
                Some((k, v)) if k.eq_ignore_ascii_case("in") => {
                    inside.push(v.trim_start_matches('#').to_owned());
                }
                Some((k, _)) if ignored_filter(k) => {}
                _ => words.push(token.to_lowercase()),
            }
        }
        let name_of = |channel: i64| {
            self.channels
                .iter()
                .find(|c| c["id"] == channel)
                .and_then(|c| c["name"].as_str())
                .unwrap_or("")
                .to_owned()
        };
        let mut hits: Vec<(i64, &Value)> = self
            .messages
            .iter()
            .filter(|(ch, _)| request.channel.is_none_or(|c| c.get() == **ch))
            .filter(|(ch, _)| inside.is_empty() || inside.contains(&name_of(**ch).to_lowercase()))
            .flat_map(|(_, m)| m.iter().map(|(id, v)| (*id, v)))
            .filter(|(id, _)| request.before.is_none_or(|b| *id < b.get()))
            .filter(|(_, v)| {
                let text = v["content"].as_str().unwrap_or("").to_lowercase();
                let user = v["user"]["username"].as_str().unwrap_or("").to_lowercase();
                words.iter().all(|w| text.contains(w.as_str()))
                    && (from.is_empty() || from.contains(&user))
            })
            .collect();
        hits.sort_by_key(|(id, _)| std::cmp::Reverse(*id));
        let limit = usize::try_from(request.limit.clamp(1, 100)).unwrap_or(100);
        let more = hits.len() > limit;
        hits.truncate(limit);
        let paged = request.sort == SearchSort::Recent || words.is_empty();
        let next_before = (paged && more)
            .then(|| hits.last().map(|(id, _)| *id))
            .flatten();
        let results: Vec<Value> = hits
            .iter()
            .map(|(id, v)| {
                let channel = v["channel_id"].as_i64().unwrap_or(0);
                json!({
                    "message_id": id, "channel_id": channel, "channel_name": name_of(channel),
                    "user": rows::author(&v["user"]), "content": v["content"], "timestamp": v["timestamp"],
                    "mentions": [], "mentions_everyone": false,
                })
            })
            .collect();
        json!({"results": results, "next_before": next_before})
    }
}

/// Filter keys the fake ignores (everything the server knows but `from:`
/// and `in:`).
fn ignored_filter(key: &str) -> bool {
    ["before", "after", "during", "has", "mentions", "pinned"]
        .iter()
        .any(|k| k.eq_ignore_ascii_case(key))
}
