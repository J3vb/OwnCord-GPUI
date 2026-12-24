//! Tests of the reducers, one file per subject.

use super::*;
use crate::delta::{DeltaKind, HistoryEdge, Rev, WindowKey};
use crate::members::ReadyMembers;
use crate::read_state::ReadPanes;
use crate::rows::{ChannelRow, Mentions, MessageKey, UnreadRow};
use owncord_proto::payloads::{
    Capabilities, ChatDeleted, ChatEdited, ChatMessage, ChatSendOk, MessageLinkPreviews,
    MessagePage, ReadyChannel, VoiceStateRow,
};
use owncord_proto::{ChannelId, ClientMessageId, MessageId, RequestId, UserId};
use std::sync::Arc;
use tokio::time::Instant;

mod common;
mod dms;
mod link_cards;
mod messages;
mod paging;
mod polls;
mod reactions;
mod ready;
mod voice;
mod windows;
