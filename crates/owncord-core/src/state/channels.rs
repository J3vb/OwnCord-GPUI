//! The channel tree, channel frames and the age gate.

use super::*;
use crate::delta::{DeltaKind, WindowKey};
use crate::rows::{ChannelRow, UnreadRow};
use owncord_proto::ChannelId;
use owncord_proto::payloads::{ChannelKind, ReadyChannel};
use std::collections::BTreeMap;
use std::sync::Arc;

fn sorted_tree(channels: &BTreeMap<ChannelId, Arc<ChannelRow>>) -> Arc<[Arc<ChannelRow>]> {
    let mut v: Vec<Arc<ChannelRow>> = channels.values().cloned().collect();
    v.sort_by_key(|c| (c.category_position, c.category_id, c.position, c.id));
    v.into()
}

impl DomainState {
    /// `nsfw_ack`: the viewer's consent for a channel changed on another of
    /// their devices.
    pub fn apply_nsfw_ack(&mut self, channel: ChannelId, acknowledged: bool) -> Vec<DeltaKind> {
        let Some(old) = self.channels.get(&channel) else {
            return Vec::new();
        };
        if old.nsfw_acknowledged == acknowledged {
            return Vec::new();
        }
        let mut row = (**old).clone();
        row.nsfw_acknowledged = acknowledged;
        self.channels.insert(channel, Arc::new(row));
        vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }]
    }

    /// The channel a window belongs to: a thread's parent, else itself.
    pub fn channel_of(&self, channel: ChannelId) -> ChannelId {
        self.threads.get(channel).map_or(channel, |t| t.parent)
    }

    /// Whether `channel`, or the channel of thread `channel`, waits for the
    /// viewer to agree to its age restriction.
    pub fn age_gated(&self, channel: ChannelId) -> bool {
        self.channels
            .get(&self.channel_of(channel))
            .is_some_and(|c| c.needs_age_consent())
    }

    /// Drops the messages held of channels the viewer has not (or no
    /// longer) agreed to view.
    pub fn unload_age_gated(&mut self) -> Vec<DeltaKind> {
        let closed: Vec<WindowKey> = (self.windows.keys())
            .filter(|w| self.age_gated(w.0))
            .copied()
            .collect();
        closed.into_iter().flat_map(|w| self.unload(w)).collect()
    }

    /// The channel tree.
    pub fn channel_tree(&self) -> Arc<[Arc<ChannelRow>]> {
        sorted_tree(&self.channels)
    }

    /// Whether `channel` is a channel, thread or open DM of this session.
    pub fn has_conversation(&self, channel: ChannelId) -> bool {
        self.channels.contains_key(&channel)
            || self.dms.contains(channel)
            || self.threads.get(channel).is_some()
    }

    /// `channel_create` or `channel_update`.
    pub fn apply_channel_upsert(&mut self, c: &ReadyChannel) -> Vec<DeltaKind> {
        // A channel that appears while connected starts with counters, or
        // nothing in it would count or be marked read.
        let counted = !self.channels.contains_key(&c.id)
            && matches!(
                c.kind,
                ChannelKind::Text | ChannelKind::Voice | ChannelKind::Announcement
            )
            && self.read.get(c.id).is_none();
        let row = match self.channels.get(&c.id) {
            Some(old) => old.updated_by(c),
            None => ChannelRow::from_wire(c),
        };
        if self.channels.get(&c.id).is_some_and(|old| **old == row) {
            return Vec::new();
        }
        self.channels.insert(c.id, Arc::new(row));
        let mut out = vec![DeltaKind::ChannelTreeChanged {
            channels: self.channel_tree(),
        }];
        if counted {
            out.extend(self.read.seed(
                c.id,
                UnreadRow {
                    unread: c.unread_count.unwrap_or(0),
                    mentions: c.mention_count.unwrap_or(0),
                    last_read: c.last_read_message_id,
                    last_message: c.last_message_id,
                },
            ));
            out.extend(self.read_sync());
        }
        out.extend(self.bring_back(c.id));
        out
    }

    /// `channel_delete`.
    pub fn apply_channel_delete(&mut self, id: ChannelId) -> Vec<DeltaKind> {
        let had_typing = self.typing.channel_gone(id);
        self.read.channel_gone(id);
        let had = self.channels.remove(&id).is_some();
        let had_window = self.windows.remove(&WindowKey(id)).is_some();
        let mut out = if had { self.take_away(id) } else { Vec::new() };
        if had || had_window {
            out.push(DeltaKind::ChannelRemoved { channel: id });
        } else if had_typing {
            out.push(DeltaKind::TypingChanged {
                channel: id,
                users: Arc::from([]),
            });
        }
        out
    }

    /// The channel as the server lists it; `None` for a DM, a thread or a
    /// channel the viewer does not see.
    pub fn channel_row(&self, channel: ChannelId) -> Option<&ChannelRow> {
        self.channels.get(&channel).map(|c| &**c)
    }
}
