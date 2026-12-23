//! The files posted in a channel (OwnCord `docs/api.md`:
//! `GET /channels/{id}/media` and `GET /channels/{id}/media/months`).

use super::Attachment;
use crate::ids::{MessageId, UserId};
use serde::Deserialize;

/// Who posted a file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelMediaUser {
    /// Their id.
    pub id: UserId,
    /// Their handle.
    pub username: String,
}

/// One posted file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelMediaItem {
    /// The file.
    pub attachment: Attachment,
    /// The message that holds it.
    pub message_id: MessageId,
    /// Who posted it.
    pub user: ChannelMediaUser,
    /// When the message was sent.
    pub timestamp: String,
}

/// `GET /api/v1/channels/{id}/media`: one page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelMediaPage {
    /// The files, in the order asked for.
    pub items: Vec<ChannelMediaItem>,
    /// Asks for the next page; empty on the last one.
    #[serde(default)]
    pub next_cursor: String,
}

/// How many files a month holds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelMediaMonth {
    /// `YYYY-MM`.
    pub month: String,
    /// The files.
    pub count: u64,
}

/// `GET /api/v1/channels/{id}/media/months`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChannelMediaMonths {
    /// Newest month first; a month without files is left out.
    pub months: Vec<ChannelMediaMonth>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_and_its_months_read_as_the_server_sends_them() {
        let page: ChannelMediaPage = serde_json::from_str(
            r#"{"items":[{"attachment":{"id":"a","filename":"x.png","size":5,"mime":"image/png",
                "url":"/api/v1/files/a"},"message_id":4,"user":{"id":2,"username":"ann","avatar":null},
                "timestamp":"2026-10-30 05:00:00"}],"next_cursor":"4_a"}"#,
        )
        .unwrap();
        let item = &page.items[0];
        assert_eq!(item.attachment.filename, "x.png");
        assert_eq!((item.message_id.get(), item.user.id.get()), (4, 2));
        assert_eq!(page.next_cursor, "4_a");
        let months: ChannelMediaMonths =
            serde_json::from_str(r#"{"months":[{"month":"2026-10","count":42}]}"#).unwrap();
        assert_eq!(months.months[0].count, 42);
    }
}
