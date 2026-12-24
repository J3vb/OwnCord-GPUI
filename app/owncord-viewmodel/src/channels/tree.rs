//! `ChannelTree`: the sidebar's channels grouped by category, with voice
//! participants under their voice channel (section 4.7, D-27).
//!
//! Grouping ported from J3vb/OwnCord `Client/src/stores/channelGroups.ts`
//! (`categoryGroups`, `keyOfChannel`; AGPL-3.0): uncategorised text first
//! (no header), then the synthetic Voice group for voice channels without a
//! category, then categories by (category position, id), then name-only
//! categories in order of their first channel. Inside a group channels are
//! sorted by (position, id), text-like before voice.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{
    CategoryId, CategoryRow, ChannelId, ChannelKind, ChannelRow, Delta, DeltaKind, SessionId,
    UserId, VoiceRoom,
};

use crate::channels::sidebar_pins::SidebarPins;

mod drafts;

mod moves;
mod voice;

#[cfg(test)]
mod moves_tests;

pub use drafts::ChannelDraft;

pub use moves::ChannelSpot;
pub use voice::{Doing, ModeratorAct, Silence, VoiceParticipant};

/// What a group is keyed by (stable across renames).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GroupKey {
    /// The channels the viewer pinned, drawn first (D-239). Only in
    /// [`ChannelTree::sidebar`]: no channel belongs to it.
    Pinned,
    /// Text channels with no category: drawn first, without a header.
    Uncategorized,
    /// Voice channels with no category: the synthetic "Voice" group.
    VoiceFallback,
    /// A real category.
    Category(CategoryId),
    /// A name-only category (servers that send no category ids).
    Named(Arc<str>),
}

impl GroupKey {
    /// The id a folded group is saved under; `None` for the group without a
    /// header, which does not fold.
    #[must_use]
    pub fn id(&self) -> Option<Cow<'static, str>> {
        match self {
            Self::Uncategorized => None,
            Self::Pinned => Some("pinned".into()),
            Self::VoiceFallback => Some("voice".into()),
            Self::Category(id) => Some(format!("cat:{id}").into()),
            Self::Named(name) => Some(format!("name:{name}").into()),
        }
    }
}

/// One group of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelGroup {
    /// The key.
    pub key: GroupKey,
    /// The category name as the server sent it; `None` for the synthetic
    /// groups (the UI labels the pinned and the voice group itself).
    pub name: Option<Arc<str>>,
    /// The channels, in sidebar order.
    pub channels: Vec<Arc<ChannelRow>>,
}

/// The channel tree of one session.
#[derive(Debug, Default)]
pub struct ChannelTree {
    session: Option<SessionId>,
    channels: Arc<[Arc<ChannelRow>]>,
    groups: Vec<ChannelGroup>,
    /// Every category, for someone who manages them, with the session it is
    /// of: it may come before that session's channels.
    categories: Option<(SessionId, Arc<[Arc<CategoryRow>]>)>,
    /// Channels shown at a place the server does not have yet.
    moved: HashMap<ChannelId, moves::Moved>,
    /// How many moves were shown.
    moves: u64,
    voice: HashMap<ChannelId, Arc<[VoiceParticipant]>>,
    rooms: Arc<[VoiceRoom]>,
}

fn is_text_like(kind: ChannelKind) -> bool {
    matches!(kind, ChannelKind::Text | ChannelKind::Announcement)
}

/// The first channel of `list` that is `wanted`, going down it from `from`
/// or up it when `step` is negative, and on from its other end. A `from`
/// that is not in it starts at the edge.
pub fn step_in(
    list: &[ChannelId],
    from: Option<ChannelId>,
    step: isize,
    wanted: impl Fn(ChannelId) -> bool,
) -> Option<ChannelId> {
    let here = from.and_then(|f| list.iter().position(|c| *c == f));
    let (before, after) = match here {
        Some(at) => (list.get(..at)?, list.get(at..)?),
        None if step < 0 => (list, &[][..]),
        None => (&[][..], list),
    };
    let skip = usize::from(here.is_some());
    let wanted = |c: &&ChannelId| wanted(**c);
    if step < 0 {
        // Up from here to the top, then from the bottom back to here.
        (before.iter().rev().chain(after.iter().rev())).find(wanted)
    } else {
        // The one here comes last: it is where a single channel wraps to.
        (after.iter().skip(skip).chain(before).chain(after.first())).find(wanted)
    }
    .copied()
}

fn ids<'a>(
    groups: impl Iterator<Item = &'a ChannelGroup>,
    kind: impl Fn(ChannelKind) -> bool,
) -> Vec<ChannelId> {
    groups
        .flat_map(|g| g.channels.iter())
        .filter(|c| kind(c.kind))
        .map(|c| c.id)
        .collect()
}

fn shown(kind: ChannelKind) -> bool {
    !matches!(kind, ChannelKind::Unknown)
}

fn key_of(c: &ChannelRow) -> GroupKey {
    if let Some(id) = c.category_id {
        return GroupKey::Category(id);
    }
    if let Some(name) = &c.category {
        return GroupKey::Named(Arc::clone(name));
    }
    if c.kind == ChannelKind::Voice {
        GroupKey::VoiceFallback
    } else {
        GroupKey::Uncategorized
    }
}

/// Groups `channels` in sidebar order (see the module docs).
pub fn group_channels(channels: &[Arc<ChannelRow>]) -> Vec<ChannelGroup> {
    let mut sorted: Vec<&Arc<ChannelRow>> = channels.iter().filter(|c| shown(c.kind)).collect();
    sorted.sort_by_key(|c| (c.position, c.id));
    // (group, rank, category position, first-seen order)
    let mut drafts: Vec<(ChannelGroup, u8, i64, usize)> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    for c in sorted {
        let key = key_of(c);
        let slot = match index.get(&key) {
            Some(&i) => i,
            None => {
                let (rank, pos, name) = match &key {
                    // `key_of` files nothing under the pinned group.
                    GroupKey::Pinned | GroupKey::Uncategorized => (0, 0, None),
                    GroupKey::VoiceFallback => (1, 0, None),
                    GroupKey::Category(_) => (
                        2,
                        c.category_position,
                        Some(c.category.clone().unwrap_or_else(|| Arc::from(""))),
                    ),
                    GroupKey::Named(n) => (3, 0, Some(Arc::clone(n))),
                };
                let order = drafts.len();
                drafts.push((
                    ChannelGroup {
                        key: key.clone(),
                        name,
                        channels: Vec::new(),
                    },
                    rank,
                    pos,
                    order,
                ));
                index.insert(key, order);
                order
            }
        };
        if let Some(d) = drafts.get_mut(slot) {
            d.0.channels.push(Arc::clone(c));
        }
    }
    drafts.sort_by(|a, b| {
        let cat = |g: &ChannelGroup| match g.key {
            GroupKey::Category(id) => id.get(),
            _ => 0,
        };
        a.1.cmp(&b.1)
            .then_with(|| {
                if a.1 == 2 {
                    a.2.cmp(&b.2).then_with(|| cat(&a.0).cmp(&cat(&b.0)))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.3.cmp(&b.3))
    });
    drafts
        .into_iter()
        .map(|(mut g, ..)| {
            // Stable partition: text-like before voice, each in position order.
            g.channels.sort_by_key(|c| c.kind == ChannelKind::Voice);
            g
        })
        .collect()
}

impl ChannelTree {
    /// An empty tree.
    pub fn new() -> Self {
        Self::default()
    }

    /// The session the tree shows.
    pub fn session(&self) -> Option<SessionId> {
        self.session
    }

    /// The groups in their own order, whatever the viewer pinned.
    pub fn groups(&self) -> &[ChannelGroup] {
        &self.groups
    }

    /// The groups as the sidebar draws them: the pinned channels first, in
    /// pin order, and out of the groups they came from. A pin this tree
    /// does not have (a DM, a channel out of reach) is skipped, and without
    /// any left there is no pinned group. A category keeps its header when
    /// all of its channels are pinned.
    pub fn sidebar(&self, pins: &SidebarPins) -> Cow<'_, [ChannelGroup]> {
        let order = self.session.map_or(&[][..], |s| pins.channels(s));
        let all = || self.groups.iter().flat_map(|g| &g.channels);
        let mut pinned: Vec<Arc<ChannelRow>> = Vec::new();
        for id in order {
            if let Some(c) = all().find(|c| c.id == *id) {
                pinned.push(Arc::clone(c));
            }
        }
        if pinned.is_empty() {
            return Cow::Borrowed(&self.groups);
        }
        let first = ChannelGroup {
            key: GroupKey::Pinned,
            name: None,
            channels: pinned,
        };
        let rest = self.groups.iter().map(|g| ChannelGroup {
            key: g.key.clone(),
            name: g.name.clone(),
            channels: g
                .channels
                .iter()
                .filter(|c| !order.contains(&c.id))
                .cloned()
                .collect(),
        });
        // The group without a header is only its channels.
        let rest = rest.filter(|g| g.key != GroupKey::Uncategorized || !g.channels.is_empty());
        Cow::Owned(std::iter::once(first).chain(rest).collect())
    }

    /// [`Self::sidebar`] for someone who manages the channels: every
    /// category is there, one without a channel too, in the server's order.
    pub fn managed_sidebar(&self, pins: &SidebarPins) -> Vec<ChannelGroup> {
        let mut groups = self.sidebar(pins).into_owned();
        let at = (groups.iter())
            .position(|g| matches!(g.key, GroupKey::Category(_) | GroupKey::Named(_)))
            .unwrap_or(groups.len());
        let mut rest = groups.split_off(at);
        for c in self.categories() {
            let key = GroupKey::Category(c.id);
            let held = rest.iter().position(|g| g.key == key);
            groups.push(match held {
                Some(i) => rest.remove(i),
                None => ChannelGroup {
                    key,
                    name: Some(Arc::clone(&c.name)),
                    channels: Vec::new(),
                },
            });
        }
        groups.extend(rest);
        groups
    }

    /// Every category in the server's order; none for someone who does not
    /// manage them.
    pub fn categories(&self) -> &[Arc<CategoryRow>] {
        match &self.categories {
            Some((session, list)) if self.session == Some(*session) => list,
            _ => &[],
        }
    }

    /// The order with `category` one place up or down, for the server;
    /// `None` at the end of the list, or when it is not in it.
    pub fn category_moved(&self, category: CategoryId, down: bool) -> Option<Vec<CategoryId>> {
        let mut order: Vec<CategoryId> = self.categories().iter().map(|c| c.id).collect();
        let at = order.iter().position(|c| *c == category)?;
        let to = at.checked_add_signed(if down { 1 } else { -1 })?;
        if to >= order.len() {
            return None;
        }
        order.swap(at, to);
        Some(order)
    }

    /// A channel by id.
    pub fn channel(&self, id: ChannelId) -> Option<&Arc<ChannelRow>> {
        self.channels.iter().find(|c| c.id == id)
    }

    /// Whether the server lets the viewer post in some channel: then no
    /// timeout and no new-member wait holds them.
    pub fn may_post_somewhere(&self) -> bool {
        self.channels.iter().any(|c| c.can_send == Some(true))
    }

    /// The text-like channels, in the order of [`Self::groups`].
    pub fn text_channels(&self) -> Vec<ChannelId> {
        ids(self.groups.iter(), is_text_like)
    }

    /// The channel opened after sign-in: the first text-like one the viewer
    /// needs to agree to nothing for, whatever they pinned.
    pub fn first_text_channel(&self) -> Option<ChannelId> {
        let opens = |id: &ChannelId| self.channel(*id).is_some_and(|c| !c.needs_age_consent());
        self.text_channels().into_iter().find(opens)
    }

    /// The text channel or forum `step` places after (or before, when
    /// negative) `from` in the order of [`Self::sidebar`], wrapping around and
    /// passing over the groups `folded` names. A `from` that is passed over
    /// steps from the edge. Only a channel that is `wanted` is stepped to.
    pub fn step_text_channel(
        &self,
        from: Option<ChannelId>,
        step: isize,
        pins: &SidebarPins,
        folded: impl Fn(&GroupKey) -> bool,
        wanted: impl Fn(ChannelId) -> bool,
    ) -> Option<ChannelId> {
        let groups = self.sidebar(pins);
        let list = ids(groups.iter().filter(|g| !folded(&g.key)), |kind| {
            is_text_like(kind) || kind == ChannelKind::Forum
        });
        step_in(&list, from, step, wanted)
    }

    /// Voice participants of `channel` (empty when nobody is in it).
    pub fn voice_participants(&self, channel: ChannelId) -> &[VoiceParticipant] {
        self.voice.get(&channel).map_or(&[], |v| v)
    }

    /// The running session of a voice channel: its start and status line.
    pub fn voice_room(&self, channel: ChannelId) -> Option<&VoiceRoom> {
        self.rooms.iter().find(|r| r.channel == channel)
    }

    /// Replaces the voice channels' running sessions. Returns whether
    /// anything changed.
    pub fn set_voice_rooms(&mut self, rooms: Arc<[VoiceRoom]>) -> bool {
        let changed = self.rooms != rooms;
        self.rooms = rooms;
        changed
    }

    /// The name of `user` as the tree lists them in voice.
    pub fn participant_name(&self, user: UserId) -> Option<&Arc<str>> {
        let mut everyone = self.voice.values().flat_map(|v| v.iter());
        everyone.find(|p| p.user == user).map(|p| &p.name)
    }

    /// Everyone in a voice channel (the member list's speaker).
    pub fn voice_users(&self) -> std::collections::HashSet<UserId> {
        self.voice
            .values()
            .flat_map(|v| v.iter().map(|p| p.user))
            .collect()
    }

    /// The voice channel each person in voice is in.
    pub fn voice_places(&self) -> HashMap<UserId, ChannelId> {
        self.voice
            .iter()
            .flat_map(|(channel, v)| v.iter().map(|p| (p.user, *channel)))
            .collect()
    }

    /// Sets the participants of a voice channel. Returns whether anything
    /// changed. Roster deltas feed this.
    pub fn set_voice_participants(
        &mut self,
        channel: ChannelId,
        people: Vec<VoiceParticipant>,
    ) -> bool {
        let same = self.voice_participants(channel) == people.as_slice();
        if same {
            return false;
        }
        if people.is_empty() {
            self.voice.remove(&channel);
        } else {
            self.voice.insert(channel, Arc::from(people));
        }
        true
    }

    /// Replaces every voice channel's participants (the roster). Returns
    /// whether anything changed.
    pub fn set_voice(&mut self, voice: HashMap<ChannelId, Vec<VoiceParticipant>>) -> bool {
        let same = voice.len() == self.voice.len()
            && voice
                .iter()
                .all(|(c, people)| self.voice_participants(*c) == people.as_slice());
        if same {
            return false;
        }
        self.voice = voice
            .into_iter()
            .filter(|(_, people)| !people.is_empty())
            .map(|(c, people)| (c, Arc::from(people)))
            .collect();
        true
    }

    /// Applies one delta of `session`. Returns whether the tree changed.
    /// A delta of another session replaces the tree only when it carries
    /// the whole tree (a new session's first `ready`).
    pub fn apply(&mut self, delta: &Delta) -> bool {
        match &delta.kind {
            DeltaKind::ChannelTreeChanged { channels } => {
                if self.session != Some(delta.session_id) {
                    self.voice.clear();
                    self.moved.clear();
                }
                self.session = Some(delta.session_id);
                if Arc::ptr_eq(&self.channels, channels) {
                    return false;
                }
                self.channels = Arc::clone(channels);
                self.regroup();
                true
            }
            DeltaKind::ChannelRemoved { channel } if self.session == Some(delta.session_id) => {
                if self.channel(*channel).is_none() {
                    return false;
                }
                let kept: Vec<_> = self
                    .channels
                    .iter()
                    .filter(|c| c.id != *channel)
                    .cloned()
                    .collect();
                self.channels = Arc::from(kept);
                self.regroup();
                self.voice.remove(channel);
                true
            }
            DeltaKind::CategoriesChanged { categories } => {
                self.categories = Some((delta.session_id, Arc::clone(categories)));
                self.session == Some(delta.session_id)
            }
            DeltaKind::SessionEnded if self.session == Some(delta.session_id) => {
                *self = Self::default();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
