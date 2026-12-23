//! Forwarding a message (protocol.md, `chat_forward`, and the `forward`
//! block of `chat_message`).

use serde::{Deserialize, Serialize};

use super::chat::Timestamp;
use super::{ClientPayload, ServerPayload};
use crate::ids::{ChannelId, ClientMessageId, MessageId};
use crate::{ClientMsgType, ServerMsgType};

/// `chat_forward` (client to server): copies one message to one target. A
/// client that forwards to several sends one frame per target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ChatForward {
    /// A retry carries the same id, so the copy is never posted twice.
    pub client_message_id: ClientMessageId,
    /// The target channel or DM.
    pub channel_id: ChannelId,
    /// The message to forward.
    pub message_id: MessageId,
}

impl ClientPayload for ChatForward {
    const TYPE: ClientMsgType = ClientMsgType::ChatForward;
}

/// `chat_forward_ok` (direct reply to `chat_forward`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChatForwardOk {
    /// The new message in the target.
    pub message_id: MessageId,
    /// The target.
    pub channel_id: ChannelId,
    /// The id the request carried.
    pub client_message_id: ClientMessageId,
    /// Answered from a receipt (a retry): nothing new was stored.
    #[serde(default)]
    pub deduplicated: bool,
}

impl ServerPayload for ChatForwardOk {
    const TYPE: ServerMsgType = ServerMsgType::ChatForwardOk;
}

/// The `forward` block of a forwarded message: where the original stands. It
/// names no author. For a forward of a forward it is the first original.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MessageForward {
    /// The original's channel, which the reader may not see.
    pub source_channel_id: ChannelId,
    /// The original; `None` once it is deleted.
    #[serde(default)]
    pub source_message_id: Option<MessageId>,
    /// When the original was sent.
    pub source_timestamp: Timestamp,
}
