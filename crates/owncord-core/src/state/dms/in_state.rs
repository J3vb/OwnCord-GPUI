//! The open DMs in the domain state: the list and the unread counters that
//! come with it, across `ready`, the DM frames and `GET /dms`.

use crate::delta::{DeltaKind, WindowKey};
use crate::rows::DmRow;
use crate::state::{DmMarks, DomainState, unread_of};
use owncord_proto::ChannelId;
use owncord_proto::payloads::{ChatDeleted, DmSummary};
use std::sync::Arc;

impl DomainState {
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
    pub(in crate::state) fn replace_dms(&mut self, list: &[DmSummary]) -> Vec<DeltaKind> {
        let diff = self.dms.replace(list);
        self.note_dm_windows();
        self.dms_uncounted.clear();
        self.dms_in_doubt.clear();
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

    /// A window may have opened before its DM was known to be one.
    fn note_dm_windows(&mut self) {
        for (w, win) in &mut self.windows {
            win.dm |= self.dms.contains(w.0);
        }
    }

    fn drop_dm(&mut self, c: ChannelId) -> Vec<DeltaKind> {
        self.windows.remove(&WindowKey(c));
        self.typing.channel_gone(c);
        self.read.channel_gone(c);
        self.dms_uncounted.remove(&c);
        self.dms_in_doubt.remove(&c);
        vec![DeltaKind::ChannelRemoved { channel: c }]
    }

    /// Whether the list has to be read again, asked once: a DM's last line
    /// was deleted, or a DM opened and nothing said what is in it.
    pub fn take_dm_list_stale(&mut self) -> bool {
        let stale = std::mem::take(&mut self.dm_list_stale);
        if stale {
            for (channel, heard) in &mut self.dms_uncounted {
                *heard = self.read.last_message(*channel);
            }
            self.dms_in_doubt
                .values_mut()
                .for_each(|asked| *asked = true);
        }
        stale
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
        self.merge_dms(std::slice::from_ref(s), marks.closes, false)
    }

    /// `GET /api/v1/dms`, read while frames kept arriving: merged, not
    /// replaced. Each summary is applied like a `dm_channel_open` (a held
    /// DM keeps a newer last line and its live counters), a DM closed after
    /// `closes_before` stays closed, and nothing is removed (closes arrive
    /// as frames; `ready` replaces the list). A DM whose counters waited for
    /// the list takes them from it, unless a message arrived that the list
    /// does not have yet: then it has to be read again.
    pub fn apply_dm_list(&mut self, list: &[DmSummary], closes_before: u64) -> Vec<DeltaKind> {
        self.merge_dms(list, closes_before, true)
    }

    /// The list that [`DomainState::take_dm_list_stale`] asked for: also the
    /// word on the DMs whose deletes left nothing unread. Another list may
    /// have been read before those deletes.
    pub fn apply_dm_reread(&mut self, list: &[DmSummary], closes_before: u64) -> Vec<DeltaKind> {
        let mut out = self.merge_dms(list, closes_before, true);
        for s in list {
            if self.dms_in_doubt.get(&s.channel_id) == Some(&true) {
                self.dms_in_doubt.remove(&s.channel_id);
                out.extend(self.read.still_unread(s.channel_id, unread_of(s)));
            }
        }
        out.extend(self.read_sync());
        out
    }

    fn merge_dms(&mut self, list: &[DmSummary], closes_before: u64, whole: bool) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut changed = false;
        for s in list {
            if self.dms.closed_since(s.channel_id, closes_before) {
                continue;
            }
            let (c, added) = self.dms.open(s);
            changed |= c;
            let asked = self.dms_uncounted.get(&s.channel_id).filter(|_| whole);
            let waits = asked.is_some();
            let heard = self.read.last_message(s.channel_id);
            // One the list left out although it was asked for later is gone.
            if heard > s.last_message_id && asked.is_some_and(|at| heard > *at) {
                self.dm_list_stale = true;
            } else if waits || added || self.read.get(s.channel_id).is_none() {
                self.dms_uncounted.remove(&s.channel_id);
                out.extend(self.read.seed(s.channel_id, unread_of(s)));
            }
        }
        if whole {
            changed |= self.dms.place(list);
        }
        self.note_dm_windows();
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
    /// open DM carries no read pointer). The frame does not say what a DM
    /// new to the list already holds, so the list is read after it.
    pub fn apply_dm_open(&mut self, s: &DmSummary) -> Vec<DeltaKind> {
        self.dms.note_frame(s.channel_id);
        let (changed, added) = self.dms.open(s);
        self.note_dm_windows();
        if added && s.last_message_id.is_none() {
            self.dms_uncounted.insert(s.channel_id, None);
            self.dm_list_stale = true;
        }
        let mut out = Vec::new();
        if added || self.read.get(s.channel_id).is_none() {
            out.extend(self.read.seed(s.channel_id, unread_of(s)));
        }
        if changed {
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
        out.extend(self.read_sync());
        out
    }

    /// A message of a DM was deleted. The counters that came with `ready`
    /// may have left it out already, and nothing says so: when the deletes
    /// leave nothing unread, the list says whether that is true.
    pub(in crate::state) fn dm_message_deleted(&mut self, d: &ChatDeleted) -> Vec<DeltaKind> {
        let c = d.channel_id;
        if !self.dms.contains(c) {
            return Vec::new();
        }
        let mut out = Vec::from_iter(self.read.dm_message_deleted(c, d.message_id));
        let nothing_left = !out.is_empty() && self.read.get(c).is_some_and(|r| r.unread == 0);
        if nothing_left || self.dms_in_doubt.contains_key(&c) {
            self.dms_in_doubt.insert(c, false);
            self.dm_list_stale = true;
        }
        if self.dms.deleted(c, d.message_id) {
            self.dm_list_stale = true;
            out.push(DeltaKind::DmsChanged {
                dms: self.dms.list(),
            });
        }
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
