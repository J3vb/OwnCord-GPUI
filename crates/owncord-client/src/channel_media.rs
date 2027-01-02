//! The files posted in a channel: the media window's pages, and how many
//! each month holds.
//!
//! As [`crate::account`], the calls hold the transport and token their
//! session had when they were made.

use owncord_core::search::query_encode;
use owncord_proto::{ChannelId, UserId};
use owncord_transport::RestCalls;

use crate::my_uploads::MAX_NAME_SEARCH_CHARS;

pub use owncord_proto::payloads::{
    ChannelMediaItem, ChannelMediaMonth, ChannelMediaMonths, ChannelMediaPage, ChannelMediaUser,
};

/// Files per page, as the current client asks for them.
pub const PAGE: u32 = 60;

/// Which files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaKind {
    /// Pictures and videos.
    #[default]
    Media,
    /// Everything else.
    Files,
}

/// The order, by message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaOrder {
    /// Newest first.
    #[default]
    Newest,
    /// Oldest first.
    Oldest,
}

/// Which files to list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaQuery {
    /// Pictures and videos, or the other files.
    pub kind: MediaKind,
    /// The order.
    pub order: MediaOrder,
    /// Text in the file name; empty for all files.
    pub name: String,
    /// Only files this user posted.
    pub from: Option<UserId>,
    /// Start at this month (`YYYY-MM`); a cursor wins over it.
    pub month: Option<String>,
    /// The time zone months are counted in (its IANA name); empty for UTC.
    pub tz: String,
    /// The `next_cursor` of the page before; `None` for the first page.
    pub cursor: Option<String>,
}

impl MediaQuery {
    /// What both calls take.
    fn filters(&self) -> String {
        let mut q = String::from(match self.kind {
            MediaKind::Media => "kind=media",
            MediaKind::Files => "kind=files",
        });
        let name: String = self.name.chars().take(MAX_NAME_SEARCH_CHARS).collect();
        if !name.is_empty() {
            q.push_str(&format!("&q={}", query_encode(&name)));
        }
        if let Some(from) = self.from {
            q.push_str(&format!("&from={from}"));
        }
        if !self.tz.is_empty() {
            q.push_str(&format!("&tz={}", query_encode(&self.tz)));
        }
        q
    }

    fn page_path(&self, channel: ChannelId) -> String {
        let order = match self.order {
            MediaOrder::Newest => "newest",
            MediaOrder::Oldest => "oldest",
        };
        let mut path = format!(
            "/api/v1/channels/{channel}/media?{}&order={order}&limit={PAGE}",
            self.filters()
        );
        if let Some(cursor) = &self.cursor {
            path.push_str(&format!("&cursor={}", query_encode(cursor)));
        } else if let Some(month) = &self.month {
            path.push_str(&format!("&month={}", query_encode(month)));
        }
        path
    }

    fn months_path(&self, channel: ChannelId) -> String {
        format!("/api/v1/channels/{channel}/media/months?{}", self.filters())
    }
}

/// The connection failed, or the server refused or sent something unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the channel's files could not be read")]
pub struct MediaError;

/// The calls over a session's transport and token.
#[derive(Debug)]
pub struct ChannelMedia {
    calls: RestCalls,
}

impl ChannelMedia {
    /// The files the account may see that `calls` are signed in to.
    #[must_use]
    pub fn new(calls: RestCalls) -> Self {
        Self { calls }
    }

    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        what: &'static str,
        path: &str,
    ) -> Result<T, MediaError> {
        let reply = self.calls.read(what, path, None).await;
        reply.map_err(|_| MediaError)
    }

    /// One page of the files in `channel`.
    ///
    /// # Errors
    ///
    /// [`MediaError`].
    pub async fn page(
        &self,
        channel: ChannelId,
        query: &MediaQuery,
    ) -> Result<ChannelMediaPage, MediaError> {
        self.read("channel media", &query.page_path(channel)).await
    }

    /// How many files each month of `channel` holds.
    ///
    /// # Errors
    ///
    /// [`MediaError`].
    pub async fn months(
        &self,
        channel: ChannelId,
        query: &MediaQuery,
    ) -> Result<ChannelMediaMonths, MediaError> {
        self.read("channel media months", &query.months_path(channel))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_names_its_filters_and_a_cursor_wins_over_the_month() {
        let channel = ChannelId::new(3).unwrap();
        let mut q = MediaQuery {
            kind: MediaKind::Files,
            order: MediaOrder::Oldest,
            name: "a&b".into(),
            from: UserId::new(7),
            month: Some("2026-10".into()),
            tz: "Europe/Brussels".into(),
            cursor: None,
        };
        let filters = "kind=files&q=a%26b&from=7&tz=Europe%2FBrussels";
        assert_eq!(
            q.page_path(channel),
            format!("/api/v1/channels/3/media?{filters}&order=oldest&limit=60&month=2026-10")
        );
        assert_eq!(
            q.months_path(channel),
            format!("/api/v1/channels/3/media/months?{filters}")
        );
        q.cursor = Some("12_x".into());
        assert!(q.page_path(channel).ends_with("&limit=60&cursor=12_x"));
        assert_eq!(
            MediaQuery::default().page_path(channel),
            "/api/v1/channels/3/media?kind=media&order=newest&limit=60"
        );
    }
}
