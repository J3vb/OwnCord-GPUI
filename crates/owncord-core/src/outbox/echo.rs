//! The local row that stands for an unsent message.

use super::*;
use crate::rows::{Byline, MessageKey, MessageRow, ReplyRef, RowState};
use owncord_proto::payloads::Attachment;
use owncord_proto::{ChannelId, ClientMessageId, UserId};
use std::sync::Arc;

impl Outbox {
    /// The echo row of `id` for author `me`.
    pub fn echo_row(
        &self,
        id: ClientMessageId,
        me: UserId,
        my_name: &Arc<str>,
    ) -> Option<MessageRow> {
        let e = self.entries.iter().find(|e| e.id == id)?;
        Some(echo(e, me, my_name))
    }

    /// Every echo row of `channel`, oldest first (a snapshot includes them).
    pub fn echoes_for(
        &self,
        channel: ChannelId,
        me: UserId,
        my_name: &Arc<str>,
    ) -> Vec<MessageRow> {
        self.entries
            .iter()
            .filter(|e| e.channel == channel)
            .map(|e| echo(e, me, my_name))
            .collect()
    }
}

/// The files as an echo shows them: cards by name, as in the current client,
/// until the server's row brings the pictures.
pub(super) fn cards(files: &Arc<[Attachment]>) -> Arc<[Attachment]> {
    files
        .iter()
        .map(|f| Attachment {
            mime_type: Some("application/octet-stream".into()),
            width: None,
            height: None,
            ..f.clone()
        })
        .collect()
}

/// When the message was sent, from its id (the server's clock), as the server
/// writes its times.
fn sent_at(id: ClientMessageId) -> Arc<str> {
    let ms = i64::try_from(id.millis()).ok();
    ms.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(|| Arc::from(""), |t| Arc::from(t.to_string()))
}

pub(super) fn echo(e: &Entry, me: UserId, my_name: &Arc<str>) -> MessageRow {
    MessageRow {
        key: MessageKey::Local(e.id),
        channel: e.channel,
        author: me,
        author_name: Arc::clone(my_name),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::clone(&e.content),
        rich: Arc::clone(&e.rich),
        timestamp: sent_at(e.id),
        edited_at: None,
        attachments: cards(&e.files),
        link_cards: Default::default(),
        client_message_id: Some(e.id),
        mentions: Default::default(),
        reply: e.reply.map(|r| {
            Arc::new(ReplyRef {
                id: r.id,
                snippet: None,
            })
        }),
        reactions: Arc::default(),
        pinned: false,
        thread: None,
        group_event: None,
        call: None,
        sticker: e.sticker.clone(),
        poll: None,
        forward: None,
        state: match e.state {
            EntryState::Pending => RowState::Pending,
            EntryState::Failed(r) => RowState::Failed(r),
        },
    }
}
