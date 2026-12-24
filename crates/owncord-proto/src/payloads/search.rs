//! Message search reply (OwnCord `docs/api.md` "GET /api/v1/search").

use super::message::lenient;
use super::{ImportedAuthor, Timestamp, WebhookAuthor};
use crate::ids::{ChannelId, MessageId, UserId};
use serde::Deserialize;
use std::fmt;

/// `GET /api/v1/search` reply.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchPage {
    /// The hits, in the order the server ranked them.
    pub results: Vec<SearchHit>,
    /// The `before` value for the next newest-first page; `null` when there
    /// are no more results, and always for relevance order with words.
    #[serde(default)]
    pub next_before: Option<MessageId>,
}

/// The author block of a hit.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchUser {
    /// Author id.
    pub id: UserId,
    /// Author handle.
    pub username: String,
    /// Avatar path or URL (validated before any fetch, TLS-8).
    #[serde(default)]
    pub avatar: Option<String>,
}

/// The sticker a hit carries; its name is what a text-less sticker shows.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SearchSticker {
    /// Sticker name.
    pub name: String,
}

/// One search hit.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct SearchHit {
    /// The message.
    pub message_id: MessageId,
    /// Its channel (a thread or forum post when `thread_parent_id` is set).
    pub channel_id: ChannelId,
    /// The channel's name as the server knows it.
    pub channel_name: String,
    /// The author.
    pub user: SearchUser,
    /// Message text (markup).
    pub content: String,
    /// When it was sent.
    pub timestamp: Timestamp,
    /// Mentioned user ids.
    #[serde(default)]
    pub mentions: Vec<UserId>,
    /// `@everyone` / `@here` in the text.
    #[serde(default)]
    pub mentions_everyone: bool,
    /// The parent channel when the hit is in a thread or forum post.
    #[serde(default)]
    pub thread_parent_id: Option<ChannelId>,
    /// A sticker sent as the message.
    #[serde(default, deserialize_with = "lenient")]
    pub sticker: Option<SearchSticker>,
    /// Shown instead of `user` for a webhook message.
    #[serde(default, deserialize_with = "lenient")]
    pub webhook_author: Option<WebhookAuthor>,
    /// Shown instead of `user` for an imported message.
    #[serde(default, deserialize_with = "lenient")]
    pub imported_author: Option<ImportedAuthor>,
}

impl fmt::Debug for SearchHit {
    /// Ids and sizes only, never the text (LOG-1).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchHit")
            .field("message_id", &self.message_id)
            .field("channel_id", &self.channel_id)
            .field("author", &self.user.id)
            .field("content_len", &self.content.len())
            .field("thread_parent_id", &self.thread_parent_id)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_the_documented_reply() {
        let page: SearchPage = serde_json::from_str(
            r#"{"results":[{"message_id":1042,"channel_id":5,"channel_name":"general",
            "user":{"id":1,"username":"alex"},"content":"...matched text...",
            "timestamp":"2026-03-14T10:30:00Z","mentions":[7],"mentions_everyone":false}],
            "next_before":1042}"#,
        )
        .unwrap();
        assert_eq!(page.next_before.map(MessageId::get), Some(1042));
        let hit = &page.results[0];
        assert_eq!(hit.message_id.get(), 1042);
        assert_eq!(hit.channel_name, "general");
        assert_eq!(hit.user.username, "alex");
        assert_eq!(hit.mentions.len(), 1);
        assert!(hit.thread_parent_id.is_none());
    }

    #[test]
    fn thread_hits_webhooks_and_the_last_page() {
        let page: SearchPage = serde_json::from_str(
            r#"{"results":[{"message_id":9,"channel_id":12,"channel_name":"idea",
            "user":{"id":2,"username":"bot","avatar":"/a.png"},"content":"",
            "timestamp":"2026-03-14T10:30:00Z","mentions":[],"mentions_everyone":true,
            "thread_parent_id":5,"sticker":{"id":null,"name":"wave","url":null},
            "webhook_author":{"name":"CI"},"imported_author":"bad","extra":1}],
            "next_before":null}"#,
        )
        .unwrap();
        assert!(page.next_before.is_none());
        let hit = &page.results[0];
        assert_eq!(hit.thread_parent_id.map(ChannelId::get), Some(5));
        assert_eq!(hit.sticker.as_ref().map(|s| s.name.as_str()), Some("wave"));
        assert_eq!(
            hit.webhook_author.as_ref().map(|w| w.name.as_str()),
            Some("CI")
        );
        assert!(
            hit.imported_author.is_none(),
            "a malformed block reads as absent"
        );
        assert!(hit.mentions_everyone);
    }

    #[test]
    fn debug_never_prints_the_text() {
        let page: SearchPage = serde_json::from_str(
            r#"{"results":[{"message_id":1,"channel_id":1,"channel_name":"c",
            "user":{"id":1,"username":"u"},"content":"secret words",
            "timestamp":"2026-03-14T10:30:00Z"}],"next_before":null}"#,
        )
        .unwrap();
        assert!(!format!("{page:?}").contains("secret"));
    }

    #[test]
    fn a_hit_without_its_id_fails() {
        assert!(
            serde_json::from_str::<SearchPage>(
                r#"{"results":[{"channel_id":1,"channel_name":"c",
                "user":{"id":1,"username":"u"},"content":"x",
                "timestamp":"2026-03-14T10:30:00Z"}],"next_before":null}"#,
            )
            .is_err()
        );
    }
}
