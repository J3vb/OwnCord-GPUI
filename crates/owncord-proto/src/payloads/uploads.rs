//! The reply to `POST /api/v1/uploads` (OwnCord `docs/api.md`).

use serde::Deserialize;

/// `POST /api/v1/uploads` reply: the stored file, not yet in a message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UploadReply {
    /// The upload id a `chat_send` names.
    pub id: String,
    /// The file name as stored.
    pub filename: String,
    /// Size in bytes.
    pub size: u64,
    /// The type the server found in the file's own bytes.
    #[serde(default)]
    pub mime: Option<String>,
    /// Image width in pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// Image height in pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// The length of a voice message in milliseconds.
    #[serde(default)]
    pub duration_ms: Option<u32>,
    /// The loudness of a voice message, as [`super::Attachment`] has it.
    #[serde(default)]
    pub waveform: Option<String>,
}

impl From<UploadReply> for super::Attachment {
    fn from(r: UploadReply) -> Self {
        Self {
            id: r.id,
            filename: r.filename,
            size: r.size,
            mime_type: r.mime,
            url: None,
            width: r.width,
            height: r.height,
            duration_ms: r.duration_ms,
            waveform: r.waveform,
        }
    }
}
