//! Messages with files: held until their uploads are done, and held again when
//! the uploads grow old.

use super::*;
use crate::rows::FailReason;
use owncord_proto::payloads::Attachment;
use owncord_proto::{ChannelId, ClientMessageId};
use std::sync::Arc;

impl Outbox {
    /// The uploads of a held entry are done: it may be written now, naming
    /// `files`, until `until` (server-corrected Unix ms). `false` for an
    /// entry that does not wait for them (any more).
    pub fn release(&mut self, id: ClientMessageId, files: Arc<[Attachment]>, until: u64) -> bool {
        let waits = |e: &&mut Entry| e.id == id && e.held && e.state == EntryState::Pending;
        let Some(e) = self.entries.iter_mut().find(waits) else {
            return false;
        };
        e.held = false;
        e.files = files;
        e.files_until = Some(until);
        true
    }

    /// Shows a held entry as failed, or (`None`) as waiting again. `false`
    /// for an entry that is not held or whose id expired.
    pub fn set_held(&mut self, id: ClientMessageId, failed: Option<FailReason>) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id && e.held) else {
            return false;
        };
        if e.state == EntryState::Failed(FailReason::Expired) {
            return false;
        }
        e.state = failed.map_or(EntryState::Pending, EntryState::Failed);
        true
    }

    /// The frame of `id` was handed to a connection.
    pub fn note_sent(&mut self, id: ClientMessageId) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.sent = true;
        }
    }

    /// Holds again every released entry that was never sent and whose
    /// uploads the server may have forgotten at `now_ms` (server-corrected
    /// Unix ms). Returns their ids.
    pub fn hold_lapsed(&mut self, now_ms: u64) -> Vec<ClientMessageId> {
        let mut out = Vec::new();
        for e in &mut self.entries {
            let waiting = matches!(
                e.state,
                EntryState::Pending | EntryState::Failed(FailReason::Timeout)
            );
            if e.held || e.sent || !waiting || !e.files_gone(now_ms) {
                continue;
            }
            e.held = true;
            e.files_until = None;
            e.state = EntryState::Pending;
            e.request = None;
            e.written_at = None;
            e.resends = 0;
            e.owed = false;
            out.push(e.id);
        }
        out
    }

    /// The upload ids `id` names.
    pub fn file_ids(&self, id: ClientMessageId) -> Vec<String> {
        let e = self.entries.iter().find(|e| e.id == id);
        e.map(|e| e.files.iter().map(|f| f.id.clone()).collect())
            .unwrap_or_default()
    }

    /// Whether a send to `channel` is on the wire and not yet answered.
    pub fn awaiting(&self, channel: ChannelId) -> bool {
        self.entries.iter().any(|e| {
            e.channel == channel && e.state == EntryState::Pending && e.written_at.is_some()
        })
    }
}
