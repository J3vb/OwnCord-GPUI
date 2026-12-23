//! A forum's tags and rules, as its managers write them: always the whole.
//! A tag sent with its id keeps its posts, one without is made, and a tag of
//! the forum that is not sent is taken off its posts.

use owncord_proto::{ChannelId, TagId};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use serde::Serialize;

/// The most tags of one forum.
pub const MAX_FORUM_TAGS: usize = 20;
/// The longest name of a tag.
pub const MAX_TAG_NAME_CHARS: usize = 20;
/// The longest emoji of a tag: a shortcode of 32 with its colons.
pub const MAX_TAG_EMOJI_CHARS: usize = 34;

/// One tag, in its place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForumTagWrite {
    /// The tag that is there already; `None` for a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<TagId>,
    /// Its name.
    pub name: String,
    /// Its emoji; empty for none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub emoji: String,
}

/// All of a forum's settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForumSettings {
    /// Its tags, in order.
    pub tags: Vec<ForumTagWrite>,
    /// A new post needs a tag.
    pub require_tag: bool,
    /// Idle minutes a new post gets, one of `AUTO_ARCHIVE_MINUTES`.
    #[serde(rename = "default_auto_archive_minutes")]
    pub auto_archive_minutes: u32,
}

/// Why a forum's settings were not saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ForumSettingsError {
    /// The user may not manage this channel (any more).
    #[error("not allowed")]
    Forbidden,
    /// The forum is not there (any more).
    #[error("not found")]
    Gone,
    /// The server refused a tag or a rule, or a tag was deleted meanwhile.
    #[error("the server refused the settings")]
    Invalid,
    /// Too many changes in a short time.
    #[error("too many requests")]
    RateLimited,
    /// Nothing was changed.
    #[error("the request failed")]
    Failed,
    /// No usable answer came; the change may have been made.
    #[error("the change may have been made")]
    Unconfirmed,
}

impl From<TransportError> for ForumSettingsError {
    fn from(e: TransportError) -> Self {
        if e.may_have_been_carried_out() {
            return Self::Unconfirmed;
        }
        match e {
            TransportError::Http {
                status,
                api_code: Some(_),
            } => match status {
                400 => Self::Invalid,
                403 => Self::Forbidden,
                404 => Self::Gone,
                429 => Self::RateLimited,
                _ => Self::Failed,
            },
            _ => Self::Failed,
        }
    }
}

pub(crate) async fn save_settings(
    transport: &Transport,
    token: &SecretString,
    forum: ChannelId,
    settings: &ForumSettings,
) -> Result<(), ForumSettingsError> {
    let path = format!("/api/v1/moderation/channels/{forum}/forum");
    transport
        .put_json(&path, settings, Some(token), None)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_proto::RestErrorCode;

    #[test]
    fn the_whole_forum_goes_out_and_a_new_tag_has_no_id() {
        let tag = |id, name: &str, emoji: &str| ForumTagWrite {
            id: TagId::new(id),
            name: name.into(),
            emoji: emoji.into(),
        };
        let settings = ForumSettings {
            tags: vec![tag(3, "Idea", ""), tag(0, "Bug", "🐛")],
            require_tag: true,
            auto_archive_minutes: 4320,
        };
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            serde_json::json!({
                "tags": [{ "id": 3, "name": "Idea" }, { "name": "Bug", "emoji": "🐛" }],
                "require_tag": true, "default_auto_archive_minutes": 4320
            })
        );
    }

    #[test]
    fn a_refusal_says_why_and_a_lost_answer_says_so() {
        use ForumSettingsError as Why;
        let http = |status, api_code| TransportError::Http { status, api_code };
        let code = Some(RestErrorCode::InvalidInput);
        for (status, why) in [
            (400, Why::Invalid),
            (403, Why::Forbidden),
            (404, Why::Gone),
            (429, Why::RateLimited),
            (409, Why::Failed),
        ] {
            assert_eq!(Why::from(http(status, code)), why);
        }
        // Not the server's own answer.
        assert_eq!(Why::from(http(403, None)), Why::Failed);
        assert_eq!(Why::from(http(502, None)), Why::Unconfirmed);
        assert_eq!(Why::from(TransportError::Dns), Why::Failed);
    }
}
