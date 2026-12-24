//! The DM list in the domain state.

use super::*;
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::DmRow;
use owncord_proto::ChannelId;
use owncord_proto::payloads::DmSummary;
use std::sync::Arc;

impl DomainState {
    // ----- DMs ------------------------------------------------------------

    /// Every open DM, most recent first.
    pub fn dm_list(&self) -> Arc<[Arc<DmRow>]> {
        self.dms.list()
    }

    /// The open DM `channel`.
    pub fn dm(&self, channel: ChannelId) -> Option<&Arc<DmRow>> {
        self.dms.get(channel)
    }

    /// Whether `channel` is an open DM.
    pub fn is_open_dm(&self, channel: ChannelId) -> bool {
        self.dms.contains(channel)
    }

    /// Replaces the DM rows; closed DMs lose their window, typing and
    /// counters. Counters are seeded by the caller.
    pub(super) fn replace_dms(&mut self, list: &[DmSummary]) -> Vec<DeltaKind> {
        let diff = self.dms.replace(list);
        let mut out = Vec::new();
        for c in diff.removed {
            out.extend(self.drop_dm(c));
        }
        if diff.changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out
    }

    fn drop_dm(&mut self, c: ChannelId) -> Vec<DeltaKind> {
        self.windows.remove(&WindowKey(c));
        self.typing.channel_gone(c);
        self.read.channel_gone(c);
        vec![DeltaKind::ChannelRemoved { channel: c }]
    }

    /// Whether a DM's last line was deleted since this was last asked: the
    /// list has to be read again for the message before it.
    pub fn take_dm_list_stale(&mut self) -> bool {
        std::mem::take(&mut self.dm_list_stale)
    }

    /// How many DMs closed so far: taken before a `GET /dms` starts, so
    /// [`DomainState::apply_dm_list`] can tell which closes it missed.
    pub fn dm_closes(&self) -> u64 {
        self.dms.closes()
    }

    /// The close and `dm_channel_open` counts now: taken before a group
    /// route is called, so [`DomainState::apply_dm_reply`] can tell what
    /// the frames already said.
    pub fn dm_marks(&self) -> DmMarks {
        DmMarks {
            closes: self.dms.closes(),
            opens: self.dms.opens(),
        }
    }

    /// The summary a group route answered with: applied like a
    /// `dm_channel_open` (so the caller sees the change before the frame),
    /// unless the group closed since `marks` (it must not come back) or a
    /// `dm_channel_open` for it arrived since (the frame is at least as new
    /// as the reply, and a reply that lost the race would undo it).
    pub fn apply_dm_reply(&mut self, s: &DmSummary, marks: DmMarks) -> Vec<DeltaKind> {
        if self.dms.opened_since(s.channel_id, marks.opens) {
            return Vec::new();
        }
        self.apply_dm_list(std::slice::from_ref(s), marks.closes)
    }

    /// `GET /api/v1/dms`, read while frames kept arriving: merged, not
    /// replaced. Each summary is applied like a `dm_channel_open` (a held
    /// DM keeps a newer last line and its live counters), a DM closed after
    /// `closes_before` stays closed, and nothing is removed (closes arrive
    /// as frames; `ready` replaces the list).
    pub fn apply_dm_list(&mut self, list: &[DmSummary], closes_before: u64) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut changed = false;
        for s in list {
            if self.dms.closed_since(s.channel_id, closes_before) {
                continue;
            }
            let (c, added) = self.dms.open(s);
            changed |= c;
            if added || self.read.get(s.channel_id).is_none() {
                out.extend(self.read.seed(s.channel_id, crate::dms::unread_of(s)));
            }
        }
        if changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// `dm_channel_open`. A DM new to the list takes the summary's
    /// counters; one already held keeps its live ones (the summary of an
    /// open DM carries no read pointer).
    pub fn apply_dm_open(&mut self, s: &DmSummary) -> Vec<DeltaKind> {
        self.dms.note_frame(s.channel_id);
        let (changed, added) = self.dms.open(s);
        let mut out = Vec::new();
        if added || self.read.get(s.channel_id).is_none() {
            out.extend(self.read.seed(s.channel_id, crate::dms::unread_of(s)));
        }
        if changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// `dm_channel_close`.
    pub fn apply_dm_close(&mut self, c: ChannelId) -> Vec<DeltaKind> {
        if !self.dms.close(c) {
            return Vec::new();
        }
        let mut out = self.drop_dm(c);
        out.push(DeltaKind::DmsChanged {
            dms: self.dms.list(),
        });
        out
    }
}
