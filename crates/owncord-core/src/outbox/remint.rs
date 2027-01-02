//! New ids for messages the server kept nothing of: their old ones came from
//! a clock that was wrong.

use owncord_proto::{ChannelId, ClientMessageId, WsErrorCode};

use super::Outbox;
use super::entry::{Entry, EntryState};
use crate::rows::FailReason;

/// An entry's old id, its new one and its channel.
pub type Reminted = (ClientMessageId, ClientMessageId, ChannelId);

impl Outbox {
    /// Gives every waiting text no connection has had an id minted from
    /// `millis`, once the server's clock is known. Returns each old id, the
    /// new one and the channel.
    pub fn remint(&mut self, millis: u64, random: impl Fn() -> [u8; 16]) -> Vec<Reminted> {
        self.remint_where(millis, random, |e| {
            !e.sent && e.state == EntryState::Pending
        })
    }

    /// The same for every text the server refused with an id from later than
    /// `millis`, which it does not take: a retry would be refused again. It
    /// kept nothing under the old id.
    pub fn remint_refused(&mut self, millis: u64, random: impl Fn() -> [u8; 16]) -> Vec<Reminted> {
        let refused = EntryState::Failed(FailReason::Refused(Some(WsErrorCode::BadRequest)));
        self.remint_where(millis, random, |e| {
            e.state == refused && e.id.millis() > millis
        })
    }

    fn remint_where(
        &mut self,
        millis: u64,
        random: impl Fn() -> [u8; 16],
        pick: impl Fn(&Entry) -> bool,
    ) -> Vec<Reminted> {
        let mut out = Vec::new();
        for e in &mut self.entries {
            if e.held || !e.files.is_empty() || !pick(e) {
                continue;
            }
            if let Some(id) = ClientMessageId::new(millis, random()) {
                out.push((e.id, id, e.channel));
                e.id = id;
                e.reminted = e.state != EntryState::Pending;
            }
        }
        if !out.is_empty() {
            self.keep();
        }
        out
    }
}
