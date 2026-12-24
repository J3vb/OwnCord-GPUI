//! Sample search hits and pages.

use owncord_client::types::{
    ChannelId, MessageId, SearchHit, SearchPage, SearchUser, Timestamp as WireTimestamp,
};

use super::{PEOPLE, id, user};

/// A search hit: message `message` of channel `channel` (named `channel_name`)
/// by sample member `author` (1 to 5), sent 2026-03-14 10:30 UTC.
pub fn search_hit(
    message: i64,
    channel: i64,
    channel_name: &str,
    author: i64,
    content: &str,
) -> SearchHit {
    SearchHit {
        message_id: id(message, MessageId::new),
        channel_id: id(channel, ChannelId::new),
        channel_name: channel_name.to_owned(),
        user: SearchUser {
            id: user(author),
            username: PEOPLE[usize::try_from(author - 1).unwrap_or(0) % PEOPLE.len()].to_owned(),
            avatar: None,
        },
        content: content.to_owned(),
        timestamp: WireTimestamp("2026-03-14T10:30:00Z".to_owned()),
        mentions: Vec::new(),
        mentions_everyone: false,
        thread_parent_id: None,
        sticker: None,
        webhook_author: None,
        imported_author: None,
    }
}

/// A search reply of `hits` with the `next_before` cursor.
pub fn search_page(hits: Vec<SearchHit>, next_before: Option<i64>) -> SearchPage {
    SearchPage {
        results: hits,
        next_before: next_before.map(|n| id(n, MessageId::new)),
    }
}
