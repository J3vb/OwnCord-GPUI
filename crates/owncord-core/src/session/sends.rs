//! The sending side of the outbox: writing what is due, echoes, retries and discards.

use crate::delta::{DeltaKind, Rev, WindowKey};
use crate::outbox::{Delivery, MAX_RETRY_WINDOW, Reminted};
use crate::rows::MessageKey;
use crate::session::{CLOCK_SLACK_MS, Live, Task, new_request_id, random_bytes, write};
use owncord_proto::payloads::ChatSendOk;
use owncord_proto::{ChannelId, ClientMessageId, RequestId};
use std::time::Duration;
use tokio::time::Instant;

impl Task {
    /// Whether the first `ready` is still due: a message minted from a wrong
    /// PC clock gets its id again once it arrives, so none is written before.
    pub(in crate::session) fn outbox_waits_for_clock(&self) -> bool {
        self.marks_held && !self.clock_known
    }

    /// The first `ready`: with a PC clock far off the server's, messages not
    /// written yet get ids the server takes.
    pub(in crate::session) fn remint_outbox(&mut self) {
        if self.domain.clock_offset_ms().unsigned_abs() <= CLOCK_SLACK_MS {
            return;
        }
        let floor = self.domain.capabilities().message_retry_floor_ms;
        let millis = self.server_now_ms().max(floor);
        let new = self.domain.outbox_mut().remint(millis, random_bytes);
        self.show_reminted(new);
    }

    /// The rows of messages that got another id.
    pub(super) fn show_reminted(&mut self, reminted: Vec<Reminted>) {
        for (old, new, channel) in reminted {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(channel),
                key: MessageKey::Local(old),
            }]);
            let d = self.domain.echo_appended(new, channel);
            self.emit(d);
        }
    }

    /// Reads the newest page of a window deep in history; offline the
    /// reconnect does.
    pub(super) fn show_present(&mut self, w: WindowKey, jumping: bool, live: Option<&Live>) {
        if live.is_none() {
            self.domain.owe_present(w);
        } else if jumping || self.domain.is_detached(w) {
            self.start_fetch(w);
        }
    }

    /// The outbox took the message `id`: its row shows and, while connected,
    /// it goes out.
    pub(super) fn queued(
        &mut self,
        id: ClientMessageId,
        channel: ChannelId,
        request: RequestId,
        live: Option<&Live>,
    ) {
        let d = self.domain.echo_appended(id, channel);
        self.emit(d);
        // Sending from deep in history shows the present.
        let w = WindowKey(channel);
        let jumping = self.domain.clear_anchor(w).map(|d| self.emit(d)).is_some();
        self.show_present(w, jumping, live);
        if let Some(l) = live {
            self.domain.outbox_mut().owe(id, Some(request));
            self.flush_outbox(l);
        }
    }

    /// Writes every outbox entry whose turn it is.
    pub(in crate::session) fn flush_outbox(&mut self, live: &Live) {
        if self.outbox_waits_for_clock() {
            return;
        }
        let now = Instant::now();
        while let Some((_, id)) = self.domain.outbox_due(now).filter(|(at, _)| *at <= now) {
            let request = self
                .domain
                .outbox_mut()
                .take_request(id)
                .unwrap_or_else(new_request_id);
            let Some(frame) = self.domain.outbox_mut().frame_for(id, request, now) else {
                return;
            };
            // A full writer queue leaves the entry for the next auth_ok.
            if write(live, Some(request), &frame) {
                self.domain.outbox_mut().note_sent(id);
            }
        }
    }

    /// `ms` of this device's clock on the server's clock.
    pub(in crate::session) fn to_server_ms(&self, ms: u64) -> u64 {
        let ms = i64::try_from(ms).unwrap_or(i64::MAX);
        u64::try_from(ms.saturating_add(self.domain.clock_offset_ms())).unwrap_or(0)
    }

    pub(in crate::session) fn server_now_ms(&self) -> u64 {
        self.to_server_ms(self.clock.now_ms())
    }

    /// Takes an entry out of the outbox and its echo off the screen; its
    /// files learn `why`.
    pub(in crate::session) fn discard(&mut self, id: ClientMessageId, why: Delivery) {
        let channel = self.domain.outbox_channel(id);
        if self.domain.outbox_mut().discard(id)
            && let Some(c) = channel
        {
            self.emit(vec![DeltaKind::MessageRemoved {
                window: WindowKey(c),
                key: MessageKey::Local(id),
            }]);
        }
        if let Some(settled) = self.file_sends.remove(&id) {
            let _ = settled.try_send(why);
        }
    }

    /// Makes room in a full outbox: drops the failed messages of channels
    /// the session does not have, which no view can show or discard. Until
    /// then they are kept, since a channel the user lost sight of can come
    /// back.
    pub(in crate::session) fn discard_unreachable_sends(&mut self) {
        if !self.clock_known {
            return;
        }
        let ids = self
            .domain
            .outbox()
            .ids_where(|c, failed| failed && !self.domain.has_conversation(c));
        for id in ids {
            self.discard(id, Delivery::Discarded);
        }
    }

    /// Tells every message with files that just left the outbox which of
    /// them were `skipped`. Called after each frame that acknowledges.
    pub(in crate::session) fn settle_file_sends(&mut self, skipped: &[String]) {
        let outbox = self.domain.outbox();
        let done: Vec<ClientMessageId> = self
            .file_sends
            .keys()
            .copied()
            .filter(|id| !outbox.contains(*id))
            .collect();
        for id in done {
            if let Some(settled) = self.file_sends.remove(&id) {
                let _ = settled.try_send(Delivery::Answered {
                    skipped: skipped.to_vec(),
                });
            }
        }
    }

    /// The server has a message of the viewer. One it had already may have
    /// been edited or deleted since, and the answer does not say so: its
    /// conversation is read again.
    pub(in crate::session) fn on_send_ok(
        &mut self,
        ok: &ChatSendOk,
        request: Option<RequestId>,
        rev: Rev,
    ) {
        let mut d = self.domain.apply_chat_send_ok(ok, request, rev);
        let (channel, slow) = self.domain.accepted_send(!ok.deduplicated, Instant::now());
        d.extend(slow);
        self.emit(d);
        if let Some(c) = channel.filter(|_| ok.deduplicated) {
            self.read_again_soon(WindowKey(c));
        }
        self.settle_file_sends(&ok.skipped_attachment_ids);
        self.reply_arrived(request);
    }

    /// An outbox entry's shown state changed.
    pub(in crate::session) fn emit_echo(&mut self, id: ClientMessageId) {
        if let Some(channel) = self.domain.outbox_channel(id) {
            let d = self.domain.echo_changed(id, channel);
            self.emit(d);
        }
    }

    pub(in crate::session) fn outbox_tick(&mut self) {
        let now = Instant::now();
        let now_ms = self.server_now_ms();
        let window = self
            .domain
            .capabilities()
            .message_retry_window_seconds
            .map_or(MAX_RETRY_WINDOW, Duration::from_secs);
        let changed = self.domain.outbox_mut().expire(now, now_ms, window);
        for id in changed {
            self.emit_echo(id);
        }
        self.hold_lapsed(now_ms);
    }

    /// Holds the entries whose uploads may be gone, and asks for new ones.
    pub(in crate::session) fn hold_lapsed(&mut self, now_ms: u64) {
        for id in self.domain.outbox_mut().hold_lapsed(now_ms) {
            self.emit_echo(id);
            if let Some(settled) = self.file_sends.get(&id) {
                let _ = settled.try_send(Delivery::Lapsed);
            }
        }
    }
}
