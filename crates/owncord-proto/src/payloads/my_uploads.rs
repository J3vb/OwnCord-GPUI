//! The user's own files (OwnCord `docs/api.md`: `GET /users/me/storage` and
//! `GET /users/me/uploads`).

use super::Attachment;
use crate::ids::ChannelId;
use serde::Deserialize;

/// `GET /api/v1/users/me/storage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct StorageUsage {
    /// What the user's files take.
    pub used_bytes: u64,
    /// What they may take; 0 for no limit.
    pub quota_bytes: u64,
}

/// Where a file is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadState {
    /// In a message.
    Message,
    /// In a deleted message.
    Deleted,
    /// Never sent.
    Pending,
    /// A current profile picture.
    Avatar,
    /// A current profile banner.
    Banner,
    /// A group DM's icon.
    GroupIcon,
    /// A use a newer server names.
    #[serde(other)]
    Unknown,
}

/// One file the user uploaded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadedFile {
    /// The file.
    pub attachment: Attachment,
    /// When it was uploaded.
    pub uploaded_at: String,
    /// The channel of the message that holds it.
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// Where it is used.
    pub state: UploadState,
    /// Whether the user can remove it now.
    pub removable: bool,
}

/// `GET /api/v1/users/me/uploads`: one page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadsReply {
    /// The files.
    pub items: Vec<UploadedFile>,
    /// Asks for the next page; absent on the last one.
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reads_every_use_a_file_can_have() {
        let page: UploadsReply = serde_json::from_str(
            r#"{"items":[
                {"attachment":{"id":"a","filename":"x.png","size":5},"uploaded_at":"2026-10-30 05:00:00",
                 "channel_id":12,"message_id":4,"state":"message","removable":true},
                {"attachment":{"id":"b","filename":"y","size":0},"uploaded_at":"",
                 "channel_id":null,"message_id":null,"state":"group_icon","removable":false},
                {"attachment":{"id":"c","filename":"z","size":1},"uploaded_at":"",
                 "state":"soundboard","removable":false}]}"#,
        )
        .unwrap();
        let states: Vec<_> = page.items.iter().map(|i| i.state).collect();
        assert_eq!(
            states,
            [
                UploadState::Message,
                UploadState::GroupIcon,
                UploadState::Unknown
            ]
        );
        assert_eq!(page.items[0].channel_id, ChannelId::new(12));
        assert_eq!(page.next_cursor, None);
    }
}
