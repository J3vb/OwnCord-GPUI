//! `ready` and the warm start: the state a session begins from.

use super::*;
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::{ChannelRow, UnreadRow};
use crate::state::ReadyMembers;
use owncord_proto::payloads::{Capabilities, DmSummary, ReadyChannel, VoiceStateRow};
use owncord_proto::{ChannelId, UserId};
use std::collections::BTreeMap;
use std::sync::Arc;

impl DomainState {
    /// Shows a warm start before the first `ready` (D-194): its channels
    /// and their counters. Ignored once the state holds channels.
    pub fn seed_warm(&mut self, warm: &crate::warm::WarmStart) -> Vec<DeltaKind> {
        if !self.channels.is_empty() || warm.channels.is_empty() {
            return Vec::new();
        }
        for c in &warm.channels {
            self.channels.insert(c.id, Arc::new(c.clone()));
        }
        let mut out = vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }];
        for (c, row) in &warm.unread {
            if self.channels.contains_key(c) {
                out.extend(self.read.seed(*c, *row));
            }
        }
        out
    }

    /// The warm start to save: the tree (at most
    /// [`owncord_persist::MAX_SNAPSHOT_CHANNELS`] rows), its counters, and
    /// `last_channel` when it is still in the tree. The status part is the
    /// session's to fill in.
    pub fn warm_start(&self, last_channel: Option<ChannelId>) -> crate::warm::WarmStart {
        let channels: Vec<ChannelRow> = self
            .channel_tree()
            .iter()
            .take(owncord_persist::MAX_SNAPSHOT_CHANNELS)
            .map(|c| crate::warm::WarmStart::kept(c))
            .collect();
        let unread = channels
            .iter()
            .filter_map(|c| self.read.get(c.id).map(|u| (c.id, u)))
            .collect();
        let last_channel = last_channel.filter(|c| channels.iter().any(|r| r.id == *c));
        crate::warm::WarmStart {
            channels,
            unread,
            last_channel,
            idle_chosen: false,
            status_timer: None,
            status_told: None,
        }
    }

    /// `ready`: replaces channels by diff (unchanged rows keep their `Arc`),
    /// capabilities, the voice roster and the clock. Windows of channels that
    /// are gone are dropped.
    pub fn apply_ready(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
    ) -> Vec<DeltaKind> {
        self.apply_ready_with_members(channels, capabilities, voice, clock_offset_ms, None)
    }

    /// [`DomainState::apply_ready`] plus the member side, all in one delta
    /// group: channels first, then members, roles and timeouts.
    pub fn apply_ready_with_members(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
        members: Option<ReadyMembers<'_>>,
    ) -> Vec<DeltaKind> {
        self.apply_ready_all(
            channels,
            capabilities,
            voice,
            clock_offset_ms,
            members,
            None,
        )
    }

    /// The whole `ready`: [`DomainState::apply_ready_with_members`] plus the
    /// open DMs when `dms` is given (`None` keeps the DMs held).
    pub fn apply_ready_all(
        &mut self,
        channels: &[ReadyChannel],
        capabilities: Capabilities,
        voice: &[VoiceStateRow],
        clock_offset_ms: Option<i64>,
        members: Option<ReadyMembers<'_>>,
        dms: Option<&[DmSummary]>,
    ) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        let mut next = BTreeMap::new();
        for c in channels {
            let row = ChannelRow::from_wire(c);
            let kept = match self.channels.get(&c.id) {
                Some(old) if **old == row => Arc::clone(old),
                _ => Arc::new(row),
            };
            next.insert(c.id, kept);
        }
        let removed: Vec<ChannelId> = self
            .channels
            .keys()
            .filter(|id| !next.contains_key(id))
            .copied()
            .collect();
        let changed = !removed.is_empty()
            || next.len() != self.channels.len()
            || next.iter().any(|(id, row)| {
                self.channels
                    .get(id)
                    .is_none_or(|old| !Arc::ptr_eq(old, row))
            });
        for id in removed {
            self.windows.remove(&WindowKey(id));
            self.typing.channel_gone(id);
            self.read.channel_gone(id);
            out.extend(self.take_away(id));
            out.push(DeltaKind::ChannelRemoved { channel: id });
        }
        for id in next.keys() {
            self.gone.named(*id);
        }
        self.channels = next;
        // An empty list is told too: that is how a server without channels
        // is known from one whose list is still to come.
        if changed || channels.is_empty() {
            out.push(DeltaKind::ChannelTreeChanged {
                channels: self.channel_tree(),
            });
        }
        self.capabilities = capabilities;
        let voice: BTreeMap<UserId, VoiceStateRow> =
            voice.iter().map(|v| (v.user_id, v.clone())).collect();
        let voice_changed = voice != *self.voice;
        for row in voice.values() {
            self.note_voice_join(row);
        }
        *self.voice.edit() = voice;
        self.retain_voice_keys();
        if let Some(offset) = clock_offset_ms {
            self.set_clock_offset(offset);
        }
        // Typing is not replayed: whatever was shown before is stale.
        out.extend(self.typing.clear());
        if let Some(m) = members {
            out.extend(self.members.apply_ready(m));
        }
        if voice_changed {
            self.voice_counts.resyncs += 1;
            out.push(self.voice_roster_changed());
        }
        let seeds: Vec<(ChannelId, UnreadRow)> = match dms {
            Some(list) => {
                out.extend(self.replace_dms(list));
                list.iter()
                    .map(|s| (s.channel_id, crate::state::unread_of(s)))
                    .collect()
            }
            None => self
                .dms
                .list()
                .iter()
                .filter_map(|r| self.read.get(r.id).map(|u| (r.id, u)))
                .collect(),
        };
        out.extend(self.read.ready_with(channels, &seeds));
        out.extend(self.read_sync());
        out
    }
}
