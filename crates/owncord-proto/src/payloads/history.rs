//! The history reads: a page of a channel's messages and the window around
//! one of them (OwnCord `docs/api.md`).

use serde::Deserialize;

use crate::ids::MessageId;

/// `GET /api/v1/channels/{id}/messages` reply (api.md). With `after` the
/// messages are oldest first; with `before`, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessagePage {
    /// The page. A message this build cannot read is left out.
    pub messages: super::Entries<super::ChatMessage>,
    /// More messages exist in the requested direction.
    #[serde(default)]
    pub has_more: bool,
}

impl MessagePage {
    /// The id of every message the server listed, the unreadable ones
    /// included.
    pub fn ids(&self) -> impl Iterator<Item = MessageId> + '_ {
        let skipped = self.messages.skipped_ids().iter();
        self.messages
            .iter()
            .map(|m| m.id)
            .chain(skipped.filter_map(|id| MessageId::new(*id)))
    }
}

/// `GET /api/v1/channels/{id}/messages/around/{messageId}` reply (api.md):
/// the window of history centred on one message, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct AroundPage {
    /// The window, oldest first. A message this build cannot read is left
    /// out.
    pub messages: super::Entries<super::ChatMessage>,
    /// Older history exists before the window.
    #[serde(default)]
    pub has_more_before: bool,
    /// Newer history exists after the window: a client showing it is
    /// detached from the live tail.
    #[serde(default)]
    pub has_more_after: bool,
}

#[cfg(test)]
mod around_tests {
    use super::*;

    #[test]
    fn decodes_the_documented_reply() {
        let p: AroundPage = serde_json::from_str(
            r#"{"messages":[{"id":5,"channel_id":1,"user":{"id":2,"username":"a"},
            "content":"x","timestamp":"2026-03-14T10:30:00Z"}],
            "has_more_before":true,"has_more_after":false}"#,
        )
        .unwrap();
        assert_eq!(p.messages.len(), 1);
        assert!(p.has_more_before && !p.has_more_after);
    }
}
