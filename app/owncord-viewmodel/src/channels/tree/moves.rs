//! Where a channel or category goes when a manager moves it, and the new
//! place shown before the server has it (D-342).
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/channelMoves.ts`, `sidebar/dragPlan.ts` and
//! `channelReorderRollback.ts`.

use std::sync::Arc;

use owncord_client::types::{
    CategoryId, ChannelCategory, ChannelId, ChannelKind, ChannelPlace, ChannelRow,
};

use super::{ChannelGroup, ChannelTree, GroupKey, group_channels};
use crate::channels::sidebar_pins::SidebarPins;

/// Where a dragged channel is let go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelSpot {
    /// The group under the pointer.
    pub group: GroupKey,
    /// The row under the pointer, and whether it is its upper half; `None`
    /// on the group's header.
    pub row: Option<(ChannelId, bool)>,
}

/// A channel shown where it was moved to while the server still has it
/// somewhere else.
#[derive(Debug, Clone)]
pub(super) struct Moved {
    to: ChannelPlace,
    /// The places the server may still say it is at: where it was, and
    /// where earlier moves on their way put it. Any other place is news and
    /// wins.
    via: Vec<(Option<CategoryId>, i64)>,
    /// The move it is part of.
    by: u64,
}

impl Moved {
    fn category(&self, row: &ChannelRow) -> Option<CategoryId> {
        match self.to.category {
            ChannelCategory::Same => row.category_id,
            ChannelCategory::None => None,
            ChannelCategory::Is(id) => Some(id),
        }
    }
}

fn is_voice(c: &ChannelRow) -> bool {
    c.kind == ChannelKind::Voice
}

/// The positions to deal out again, lowest first. The server allows equal
/// ones (new channels often are), which would leave the order open, so those
/// go up by one. Where there is no room above, they start again at 0.
fn slots(channels: &[Arc<ChannelRow>]) -> Vec<i64> {
    let mut slots: Vec<i64> = channels.iter().map(|c| c.position).collect();
    spread(&mut slots);
    slots
}

fn spread(slots: &mut [i64]) {
    slots.sort_unstable();
    let count = slots.len() as i64;
    if slots.last().is_some_and(|s| s.checked_add(count).is_none()) {
        for (place, slot) in (0..).zip(slots) {
            *slot = place;
        }
        return;
    }
    let mut last = None;
    for slot in slots {
        if let Some(last) = last.filter(|l| *slot <= *l) {
            *slot = last + 1;
        }
        last = Some(*slot);
    }
}

/// `order` on `slots`: the channels whose position changes, and `moved` when
/// its category does.
fn deal(
    order: &[Arc<ChannelRow>],
    slots: &[i64],
    moved: ChannelId,
    category: ChannelCategory,
) -> Vec<ChannelPlace> {
    let placed = order.iter().zip(slots).filter_map(|(c, position)| {
        let category = if c.id == moved {
            category
        } else {
            ChannelCategory::Same
        };
        let stays = c.position == *position && category == ChannelCategory::Same;
        (!stays).then_some(ChannelPlace {
            channel: c.id,
            position: *position,
            category,
        })
    });
    placed.collect()
}

impl ChannelTree {
    /// The channels with the places a move on its way gave them.
    fn placed(&self) -> Vec<Arc<ChannelRow>> {
        let row = |c: &Arc<ChannelRow>| {
            let Some(moved) = self.moved.get(&c.id) else {
                return Arc::clone(c);
            };
            let mut row = ChannelRow::clone(c);
            row.position = moved.to.position;
            match moved.to.category {
                ChannelCategory::Same => {}
                ChannelCategory::None => {
                    (row.category_id, row.category) = (None, None);
                    row.category_position = 0;
                }
                ChannelCategory::Is(id) => {
                    let known = self.categories().iter().find(|k| k.id == id);
                    let peer = self.channels.iter().find(|p| p.category_id == Some(id));
                    row.category_id = Some(id);
                    row.category = (known.map(|k| Arc::clone(&k.name)))
                        .or_else(|| peer.and_then(|p| p.category.clone()));
                    row.category_position = (known.map(|k| k.position))
                        .or(peer.map(|p| p.category_position))
                        .unwrap_or_default();
                }
            }
            Arc::new(row)
        };
        self.channels.iter().map(row).collect()
    }

    /// Groups the channels again, after they changed. A channel the server
    /// put somewhere else than expected is where the server says.
    pub(super) fn regroup(&mut self) {
        self.rows_changed();
        let channels = &self.channels;
        self.moved.retain(|id, moved| {
            let row = channels.iter().find(|c| c.id == *id);
            row.is_some_and(|c| moved.via.contains(&(c.category_id, c.position)))
        });
        self.groups = if self.moved.is_empty() {
            group_channels(&self.channels)
        } else {
            group_channels(&self.placed())
        };
    }

    /// Shows `places` at once. Returns the number to end it with, once the
    /// server answered.
    pub fn show_moved(&mut self, places: &[ChannelPlace]) -> u64 {
        self.moves += 1;
        for to in places {
            let Some(row) = self.channels.iter().find(|c| c.id == to.channel) else {
                continue;
            };
            let mut via = vec![(row.category_id, row.position)];
            let mut to = *to;
            if let Some(before) = self.moved.remove(&to.channel) {
                // The category of a move on its way still counts.
                if to.category == ChannelCategory::Same {
                    to.category = before.to.category;
                }
                let place = (before.category(row), before.to.position);
                via.extend(before.via);
                via.push(place);
            }
            let by = self.moves;
            self.moved.insert(to.channel, Moved { to, via, by });
        }
        self.regroup();
        self.moves
    }

    /// Ends move `by`: what the server did not confirm goes back. Returns
    /// whether anything changed.
    pub fn end_moved(&mut self, by: u64) -> bool {
        let before = self.moved.len();
        self.moved.retain(|_, moved| moved.by != by);
        if self.moved.len() == before {
            return false;
        }
        self.regroup();
        true
    }

    /// `channel` one place up or down among the channels of its kind next to
    /// it in the sidebar, passing over the ones `left_out` there; `None` at the
    /// end, and for a pinned channel, which has no place there.
    pub fn channel_step(
        &self,
        channel: ChannelId,
        down: bool,
        pins: &SidebarPins,
        left_out: impl Fn(ChannelId) -> bool,
    ) -> Option<Vec<ChannelPlace>> {
        let group = self.own_group(channel, pins)?;
        let voice = group.channels.iter().find(|c| c.id == channel)?;
        let voice = is_voice(voice);
        let mut order = group.channels;
        order.retain(|c| is_voice(c) == voice && (c.id == channel || !left_out(c.id)));
        let slots = slots(&order);
        let at = order.iter().position(|c| c.id == channel)?;
        let to = at.checked_add_signed(if down { 1 } else { -1 })?;
        if to >= order.len() {
            return None;
        }
        order.swap(at, to);
        Some(deal(&order, &slots, channel, ChannelCategory::Same))
    }

    /// The group `channel` has its row in, unless that is the pinned one.
    fn own_group(&self, channel: ChannelId, pins: &SidebarPins) -> Option<ChannelGroup> {
        let groups = self.sidebar(pins);
        let own = groups
            .iter()
            .find(|g| g.channels.iter().any(|c| c.id == channel))?;
        (own.key != GroupKey::Pinned).then(|| own.clone())
    }

    /// What letting `channel` go on `spot` changes: nothing on its own
    /// place, `None` where it cannot go.
    pub fn channel_drop(
        &self,
        channel: ChannelId,
        spot: &ChannelSpot,
        pins: &SidebarPins,
    ) -> Option<Vec<ChannelPlace>> {
        let own = self.own_group(channel, pins)?;
        let dragged = Arc::clone(own.channels.iter().find(|c| c.id == channel)?);
        let voice = is_voice(&dragged);
        // Text channels are always above voice channels.
        let (key, category) = match &spot.group {
            GroupKey::Category(id) => (spot.group.clone(), ChannelCategory::Is(*id)),
            GroupKey::Uncategorized if voice => (GroupKey::VoiceFallback, ChannelCategory::None),
            GroupKey::Uncategorized => (GroupKey::Uncategorized, ChannelCategory::None),
            GroupKey::VoiceFallback if voice => (GroupKey::VoiceFallback, ChannelCategory::None),
            // Nothing is filed under the pinned group, and a category
            // without an id cannot be named to the server.
            GroupKey::VoiceFallback | GroupKey::Pinned | GroupKey::Named(_) => {
                if spot.group != own.key || spot.group == GroupKey::Pinned {
                    return None;
                }
                (own.key.clone(), ChannelCategory::Same)
            }
        };
        let stays = key == own.key;
        let category = if stays {
            ChannelCategory::Same
        } else {
            category
        };
        // In its own group the rows on screen count; elsewhere the pinned
        // ones keep their place too.
        let peers: Vec<Arc<ChannelRow>> = if stays {
            own.channels
        } else {
            let there = self.groups.iter().find(|g| g.key == key);
            there.map(|g| g.channels.clone()).unwrap_or_default()
        };
        let mut slots = slots(&peers);
        if !stays {
            // One more place, after the group's; an empty group starts
            // after every channel.
            let highest = |c: &[Arc<ChannelRow>]| c.iter().map(|c| c.position).max();
            let last = highest(&peers).or_else(|| highest(&self.channels));
            slots.push(last.map_or(0, |p| p.saturating_add(1)));
            spread(&mut slots);
        }
        let mut order = peers;
        order.retain(|c| c.id != channel);
        let texts = order.iter().filter(|c| !is_voice(c)).count();
        let end = if voice { order.len() } else { texts };
        let to = match spot.row {
            None => end,
            Some((row, _)) if row == channel => return Some(Vec::new()),
            Some((row, before)) => match order.iter().position(|c| c.id == row) {
                Some(at) if order.get(at).is_some_and(|c| is_voice(c) == voice) => {
                    at + usize::from(!before)
                }
                // On a row of the other kind: next to where the kinds meet,
                // which within one group moves nothing.
                Some(_) if stays => return None,
                Some(_) => texts,
                None => end,
            },
        };
        order.insert(to.min(order.len()), dragged);
        Some(deal(&order, &slots, channel, category))
    }

    /// The order of the categories with `category` right before or after
    /// `other`, for the server; `None` when that changes nothing.
    pub fn category_drop(
        &self,
        category: CategoryId,
        other: CategoryId,
        before: bool,
    ) -> Option<Vec<CategoryId>> {
        let now: Vec<CategoryId> = self.categories().iter().map(|c| c.id).collect();
        let mut order: Vec<_> = now.iter().copied().filter(|c| *c != category).collect();
        let at = order.iter().position(|c| *c == other)? + usize::from(!before);
        order.insert(at, category);
        (now.contains(&category) && order != now).then_some(order)
    }
}
