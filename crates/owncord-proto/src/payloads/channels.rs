//! Channel frames (protocol.md "Channel Updates"): `channel_create`,
//! `channel_update` (both the full channel object) and `channel_delete`.

use super::{ReadyChannel, ServerPayload};
use crate::ServerMsgType;
use crate::ids::ChannelId;
use serde::Deserialize;

/// `channel_create` (server to client, targeted, unsequenced): the full
/// channel object with this viewer's verdicts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct ChannelCreate(pub ReadyChannel);

impl ServerPayload for ChannelCreate {
    const TYPE: ServerMsgType = ServerMsgType::ChannelCreate;
}

/// `channel_update` (server to client, sequenced broadcast): the full
/// channel object without per-viewer verdicts (absent verdicts keep their
/// earlier value).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct ChannelUpdate(pub ReadyChannel);

impl ServerPayload for ChannelUpdate {
    const TYPE: ServerMsgType = ServerMsgType::ChannelUpdate;
}

/// `channel_delete` (server to client, sequenced broadcast).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ChannelDelete {
    /// The deleted channel.
    pub id: ChannelId,
}

impl ServerPayload for ChannelDelete {
    const TYPE: ServerMsgType = ServerMsgType::ChannelDelete;
}
