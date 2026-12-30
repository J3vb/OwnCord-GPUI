//! The viewer's own sends: the acknowledgement, the echo rows, slow mode and
//! refusals.

use super::messages::Placed;
use super::*;
use crate::delta::{DeltaKind, Rev, WindowKey};
use crate::outbox::Ack;
use crate::rows::{Byline, ChannelRow, MessageKey, MessageRow, ReplyRef, RowState};
use owncord_proto::payloads::ChatSendOk;
use owncord_proto::{ChannelId, ClientMessageId, RequestId, WsErrorCode};
use std::sync::Arc;
use tokio::time::Instant;

/// The rows of the messages of `w` not delivered yet, which stand at its end.
pub(super) fn echo_rows(outbox: &Outbox, me: Option<&Me>, w: WindowKey) -> Vec<Arc<MessageRow>> {
    me.map_or_else(Vec::new, |me| {
        let rows = outbox.echoes_for(w.0, me.id, &me.name);
        rows.into_iter().map(Arc::new).collect()
    })
}

impl DomainState {
    /// `chat_send_ok`, matched by `client_message_id` or envelope id.
    pub fn apply_chat_send_ok(
        &mut self,
        ok: &ChatSendOk,
        request: Option<RequestId>,
        rev: Rev,
    ) -> Vec<DeltaKind> {
        let ack = self
            .outbox
            .acknowledge(ok.client_message_id, request, ok.message_id);
        let mut out = Vec::new();
        if let Ack::Reconciled { channel, .. } = &ack {
            out.extend(self.wrote(*channel, ok.message_id));
        }
        out.extend(self.echo_acknowledged(ok, ack, rev));
        out
    }

    /// The echo of an accepted message becomes the message.
    fn echo_acknowledged(&mut self, ok: &ChatSendOk, ack: Ack, rev: Rev) -> Vec<DeltaKind> {
        let Ack::Reconciled {
            local,
            channel,
            content,
            rich,
            reply,
            files,
            sticker,
        } = ack
        else {
            return Vec::new();
        };
        let w = WindowKey(channel);
        let Some(me) = self.me.clone() else {
            return Vec::new();
        };
        let Some(win) = self.windows.get_mut(&w) else {
            return Vec::new();
        };
        // History may already hold the row: merge by message id.
        if let Some(existing) = win.rows.get(&ok.message_id) {
            return vec![DeltaKind::EchoReconciled {
                window: w,
                local,
                row: Arc::clone(existing),
            }];
        }
        let row = Arc::new(MessageRow {
            key: MessageKey::Server(ok.message_id),
            channel,
            author: me.id,
            author_name: me.name,
            byline: Byline::Member,
            author_avatar: None,
            kind: None,
            content,
            rich,
            timestamp: Arc::from(ok.timestamp.0.as_str()),
            edited_at: None,
            attachments: files
                .iter()
                .filter(|f| !ok.skipped_attachment_ids.contains(&f.id))
                .cloned()
                .collect(),
            link_cards: Default::default(),
            client_message_id: Some(local),
            mentions: Default::default(),
            reply: reply.map(|id| ReplyRef::to(id, win.rows.get(&id).map(|r| &**r))),
            reactions: Arc::default(),
            pinned: false,
            thread: None,
            group_event: None,
            call: None,
            sticker,
            poll: None,
            forward: None,
            state: RowState::Delivered,
        });
        let unloaded = match Self::insert_row(win, w, Arc::clone(&row), ok.message_id) {
            Placed::Rows { at_end: false, .. } => return vec![self.snapshot(w, rev)],
            Placed::Rows { unloaded, .. } => unloaded,
            // The row is not on screen; its echo goes.
            Placed::Held | Placed::Unread => {
                return vec![DeltaKind::MessageRemoved {
                    window: w,
                    key: MessageKey::Local(local),
                }];
            }
        };
        let mut out = vec![DeltaKind::EchoReconciled {
            window: w,
            local,
            row,
        }];
        out.extend(unloaded);
        out
    }

    /// A user send: the echo row is appended to its window, if open.
    pub fn echo_appended(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, true)
    }

    /// An echo's state changed (failed, retried).
    pub fn echo_changed(&self, id: ClientMessageId, channel: ChannelId) -> Vec<DeltaKind> {
        self.echo_delta(id, channel, false)
    }

    fn echo_delta(
        &self,
        id: ClientMessageId,
        channel: ChannelId,
        appended: bool,
    ) -> Vec<DeltaKind> {
        let w = WindowKey(channel);
        let (Some(me), true) = (&self.me, self.windows.contains_key(&w)) else {
            return Vec::new();
        };
        let Some(row) = self.outbox.echo_row(id, me.id, &me.name) else {
            return Vec::new();
        };
        let row = Arc::new(row);
        if appended {
            vec![DeltaKind::MessagesAppended {
                window: w,
                rows: vec![row],
            }]
        } else {
            vec![DeltaKind::MessageReplaced { window: w, row }]
        }
    }

    /// The channel in which the server took a message of the viewer since the
    /// last call: slow mode counts from `now` where it holds the viewer back.
    /// `counted` is false for one it had already stored.
    pub fn accepted_send(
        &mut self,
        counted: bool,
        now: Instant,
    ) -> (Option<ChannelId>, Vec<DeltaKind>) {
        let accepted = self.outbox.take_accepted();
        let slow = accepted
            .filter(|_| counted)
            .map(|c| self.start_slow_mode(c, now));
        (accepted, slow.unwrap_or_default())
    }

    /// Slow mode holds the viewer back in `channel` from `now`.
    pub fn start_slow_mode(&self, channel: ChannelId, now: Instant) -> Vec<DeltaKind> {
        self.channel_row(channel)
            .and_then(ChannelRow::slow_mode)
            .map(|_| DeltaKind::SlowModeStarted {
                channel,
                at: now.into_std(),
            })
            .into_iter()
            .collect()
    }

    /// An `error` answered an outbox send: the echo fails.
    pub fn refuse_send(
        &mut self,
        request: RequestId,
        code: Option<WsErrorCode>,
    ) -> Option<(ClientMessageId, ChannelId)> {
        let id = self.outbox.refuse(request, code)?;
        let channel = self.outbox_channel(id)?;
        Some((id, channel))
    }

    /// The next outbox entry to write and when its turn is: slow mode
    /// spaces the messages queued for a channel that holds the viewer to it.
    pub fn outbox_due(
        &self,
        now: tokio::time::Instant,
    ) -> Option<(tokio::time::Instant, ClientMessageId)> {
        self.outbox.next_due(now, |channel| {
            let secs = self
                .channel_row(channel)
                .filter(|c| c.can_bypass_slow_mode != Some(true))
                .map_or(0, |c| c.slow_mode);
            std::time::Duration::from_secs(u64::from(secs))
        })
    }

    /// The channel of an outbox entry.
    pub fn outbox_channel(&self, id: ClientMessageId) -> Option<ChannelId> {
        let me = self.me.as_ref()?;
        self.outbox.echo_row(id, me.id, &me.name).map(|r| r.channel)
    }
}
