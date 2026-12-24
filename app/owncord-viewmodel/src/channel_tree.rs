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

use crate::identity::Shield;
use owncord_client::types::{
    CategoryId, CategoryRow, ChannelId, ChannelKind, ChannelRow, Delta, DeltaKind, SessionId,
    UserId, VoiceRoom,
};

use crate::sidebar_pins::SidebarPins;

mod drafts;
mod moves;
#[cfg(test)]
mod moves_tests;
mod revisions;

pub use drafts::ChannelDraft;
pub use moves::ChannelSpot;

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

/// A user in a voice channel, as the tree lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceParticipant {
    /// The user.
    pub user: UserId,
    /// Display name.
    pub name: Arc<str>,
    /// Speaking now (the speaking ring).
    pub speaking: bool,
    /// Their camera is on.
    pub camera: bool,
    /// They share their screen.
    pub live: bool,
    /// They share music, in the user's own call.
    pub music: bool,
    /// The user listens to it.
    pub heard: bool,
    /// What they play or listen to, under their name (UI-182).
    pub doing: Option<Doing>,
    /// Muted or deafened; `None` for neither.
    pub silence: Option<Silence>,
    /// How far their identity is trusted, in the user's own call.
    pub shield: Option<Shield>,
}

/// What a participant does beside the call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    /// Plays this game.
    Game(Arc<str>),
    /// Listens to this song.
    Song(Arc<str>),
}

/// A participant's mute or deafen as their row shows it (UI-56): one icon,
/// a deafen before a mute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    /// The deafen icon, not the mute one.
    pub deafened: bool,
    /// What a moderator did: the icon is red and says so.
    pub by_moderator: Option<ModeratorAct>,
}

/// What a moderator took from a participant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeratorAct {
    /// Their microphone.
    Muted,
    /// Their hearing too.
    Deafened,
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
    revs: revisions::Revisions,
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
        let place: HashMap<ChannelId, usize> =
            order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let mut pinned: Vec<Option<Arc<ChannelRow>>> = vec![None; order.len()];
        for c in self.groups.iter().flat_map(|g| &g.channels) {
            if let Some(at) = place.get(&c.id).and_then(|i| pinned.get_mut(*i)) {
                *at = Some(Arc::clone(c));
            }
        }
        let pinned: Vec<Arc<ChannelRow>> = pinned.into_iter().flatten().collect();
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
                .filter(|c| !place.contains_key(&c.id))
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
        let mut rest: Vec<Option<ChannelGroup>> = groups.drain(at..).map(Some).collect();
        let held: HashMap<GroupKey, usize> = (rest.iter().flatten().enumerate())
            .map(|(i, g)| (g.key.clone(), i))
            .collect();
        for c in self.categories() {
            let key = GroupKey::Category(c.id);
            let group = held.get(&key).and_then(|i| rest.get_mut(*i)?.take());
            groups.push(group.unwrap_or_else(|| ChannelGroup {
                key,
                name: Some(Arc::clone(&c.name)),
                channels: Vec::new(),
            }));
        }
        groups.extend(rest.into_iter().flatten());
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
        self.note_places(&voice);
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
pub(crate) mod tests {
    use super::*;
    use owncord_client::types::{NotificationLevel, Rev, ServerPolicies};

    pub(crate) fn row(
        id: i64,
        name: &str,
        kind: ChannelKind,
        cat: Option<(i64, &str, i64)>,
        pos: i64,
    ) -> Arc<ChannelRow> {
        Arc::new(ChannelRow {
            id: ChannelId::new(id).unwrap(),
            name: Arc::from(name),
            kind,
            category_id: cat.map(|c| CategoryId::new(c.0).unwrap()),
            category: cat.map(|c| Arc::from(c.1)),
            category_position: cat.map_or(0, |c| c.2),
            position: pos,
            topic: None,
            can_send: None,
            can_attach: None,
            can_bypass_slow_mode: None,
            slow_mode: 0,
            text_chat: None,
            can_delete_others: None,
            can_pin: None,
            can_react: None,
            voice: owncord_client::types::VoiceRules::default(),
            nsfw: false,
            private: false,
            nsfw_acknowledged: false,
            notification_default: NotificationLevel::Unset,
            forum: None,
        })
    }

    /// A manager's sidebar follows the server's list: an empty category has
    /// its place, one the list does not have yet stays, and the list of
    /// another session does not count.
    #[test]
    fn a_manager_sees_every_category() {
        let session = SessionId::new(1).unwrap();
        let mut t = ChannelTree::new();
        let list = |ids: &[(i64, &str)]| DeltaKind::CategoriesChanged {
            categories: (ids.iter().zip(0..))
                .map(|((id, name), position)| {
                    Arc::new(CategoryRow {
                        id: CategoryId::new(*id).unwrap(),
                        name: Arc::from(*name),
                        position,
                    })
                })
                .collect(),
        };
        let apply = |t: &mut ChannelTree, session_id, kind| {
            t.apply(&Delta {
                session_id,
                rev: Rev(1),
                kind,
            })
        };
        // Before the channels.
        apply(&mut t, session, list(&[(7, "Empty"), (5, "B"), (4, "A")]));
        let channels = Arc::from(vec![
            row(1, "loose", ChannelKind::Text, None, 0),
            row(2, "a", ChannelKind::Text, Some((4, "A", 0)), 0),
            row(3, "b", ChannelKind::Text, Some((5, "B", 1)), 0),
            row(6, "new", ChannelKind::Text, Some((8, "New", 2)), 0),
        ]);
        apply(&mut t, session, DeltaKind::ChannelTreeChanged { channels });
        let none = &SidebarPins::new();
        let shown = |t: &ChannelTree| {
            let groups = t.managed_sidebar(none);
            names(&groups)
                .into_iter()
                .map(|(name, _)| name.unwrap_or_default())
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&t), ["", "Empty", "B", "A", "New"]);
        let id = |n| CategoryId::new(n).unwrap();
        assert_eq!(t.category_moved(id(7), false), None);
        assert_eq!(t.category_moved(id(8), true), None, "not in the list");
        let moved = t.category_moved(id(5), true);
        assert_eq!(moved, Some([7, 4, 5].map(id).to_vec()));

        let other = SessionId::new(2).unwrap();
        apply(&mut t, other, list(&[(9, "Other")]));
        assert_eq!(shown(&t), ["", "A", "B", "New"]);
    }

    fn names(groups: &[ChannelGroup]) -> Vec<(Option<String>, Vec<String>)> {
        groups
            .iter()
            .map(|g| {
                (
                    g.name.as_deref().map(str::to_owned),
                    g.channels.iter().map(|c| c.name.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn groups_follow_the_current_client_order() {
        use ChannelKind::{Text, Voice};
        let rows = vec![
            row(5, "lounge", Voice, None, 0),
            row(1, "general", Text, None, 2),
            row(2, "rules", Text, None, 1),
            row(7, "dev-voice", Voice, Some((9, "Dev", 2)), 0),
            row(6, "dev", Text, Some((9, "Dev", 2)), 1),
            row(8, "art", Text, Some((3, "Art", 1)), 0),
            row(9, "mystery", ChannelKind::Unknown, None, 0),
        ];
        let g = group_channels(&rows);
        assert_eq!(
            names(&g),
            vec![
                (None, vec!["rules".into(), "general".into()]),
                (None, vec!["lounge".into()]),
                (Some("Art".into()), vec!["art".into()]),
                (Some("Dev".into()), vec!["dev".into(), "dev-voice".into()]),
            ]
        );
        assert_eq!(g[1].key, GroupKey::VoiceFallback);
    }

    /// The pins of session 1.
    fn pins(ids: &[i64]) -> SidebarPins {
        let mut policies = ServerPolicies::default();
        policies.sidebar_pins = true;
        let channels = ids.iter().filter_map(|id| ChannelId::new(*id)).collect();
        let mut pins = SidebarPins::new();
        for kind in [
            DeltaKind::PoliciesChanged {
                policies: Arc::new(policies),
            },
            DeltaKind::SidebarPinsChanged { channels },
        ] {
            pins.apply(&Delta {
                session_id: SessionId::new(1).unwrap(),
                rev: Rev(1),
                kind,
            });
        }
        pins
    }

    #[test]
    fn pinned_channels_come_first_and_leave_their_groups() {
        use ChannelKind::{Text, Voice};
        let rows = vec![
            row(1, "general", Text, None, 0),
            row(6, "dev", Text, Some((9, "Dev", 2)), 0),
            row(7, "dev-voice", Voice, Some((9, "Dev", 2)), 1),
            row(8, "art", Text, Some((3, "Art", 1)), 0),
        ];
        let mut t = ChannelTree::new();
        t.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::ChannelTreeChanged {
                channels: Arc::from(rows),
            },
        });
        let list = |ids: &[i64]| names(&t.sidebar(&pins(ids)));
        let own = names(t.groups());
        assert_eq!(list(&[]), own);
        assert_eq!(list(&[99, 100]), own, "no channel of this tree");

        let some = |n: &str| Some(n.to_owned());
        assert_eq!(
            list(&[7, 99, 1, 8]),
            vec![
                (
                    None,
                    vec!["dev-voice".into(), "general".into(), "art".into()]
                ),
                (some("Art"), vec![]),
                (some("Dev"), vec!["dev".into()]),
            ],
            "in pin order, and an emptied category keeps its header"
        );
        assert_eq!(names(t.groups()), own, "the tree itself stays");

        let step = |from: i64, folded: Option<GroupKey>| {
            let shut = |k: &GroupKey| Some(k) == folded.as_ref();
            t.step_text_channel(ChannelId::new(from), 1, &pins(&[8, 1]), shut, |_| true)
        };
        assert_eq!(
            step(8, None),
            ChannelId::new(1),
            "as the sidebar draws them"
        );
        assert_eq!(step(1, None), ChannelId::new(6));
        assert_eq!(step(6, Some(GroupKey::Pinned)), ChannelId::new(6));
        assert_eq!(t.first_text_channel(), ChannelId::new(1));
    }

    /// The sidebar is built for each drawing: a long list of pins costs no
    /// more than one look at each channel.
    #[test]
    fn many_channels_and_pins_are_sorted_in_one_pass() {
        let named = |id| row(id, "c", ChannelKind::Text, Some((id, "Cat", id)), 0);
        let mut t = ChannelTree::new();
        t.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::ChannelTreeChanged {
                channels: (1..=20_000).map(named).collect(),
            },
        });
        let far: Vec<i64> = (19_999..120_000).rev().collect();
        let groups = t.sidebar(&pins(&far));
        let first: Vec<i64> = groups[0].channels.iter().map(|c| c.id.get()).collect();
        assert_eq!(first, [20_000, 19_999]);
        assert_eq!(groups.len(), 20_001);
    }

    #[test]
    fn deltas_replace_remove_and_end() {
        let s = SessionId::new(1).unwrap();
        let mut t = ChannelTree::new();
        let rows: Arc<[Arc<ChannelRow>]> = Arc::from(vec![
            row(1, "general", ChannelKind::Text, None, 0),
            row(2, "random", ChannelKind::Text, None, 1),
            row(10, "Voice", ChannelKind::Voice, None, 2),
        ]);
        let d = |kind| Delta {
            session_id: s,
            rev: Rev(1),
            kind,
        };
        assert!(t.apply(&d(DeltaKind::ChannelTreeChanged {
            channels: Arc::clone(&rows)
        })));
        assert!(
            !t.apply(&d(DeltaKind::ChannelTreeChanged { channels: rows })),
            "same Arc"
        );
        assert_eq!(t.first_text_channel(), ChannelId::new(1));
        let c2 = ChannelId::new(2).unwrap();
        let open = |_: &GroupKey| false;
        let none = &SidebarPins::new();
        assert_eq!(
            t.step_text_channel(ChannelId::new(1), 1, none, open, |_| true),
            Some(c2)
        );
        assert_eq!(
            t.step_text_channel(Some(c2), 1, none, open, |_| true),
            ChannelId::new(1),
            "wraps"
        );
        assert_eq!(
            t.step_text_channel(None, -1, none, open, |_| true),
            Some(c2)
        );
        let shut = |k: &GroupKey| *k == GroupKey::Uncategorized;
        assert_eq!(t.step_text_channel(Some(c2), 1, none, shut, |_| true), None);
        let v = ChannelId::new(10).unwrap();
        let mira = VoiceParticipant {
            user: UserId::new(3).unwrap(),
            name: Arc::from("Mira"),
            speaking: false,
            camera: false,
            live: false,
            music: false,
            heard: false,
            doing: None,
            silence: None,
            shield: None,
        };
        assert!(t.set_voice(HashMap::from([(v, vec![mira])])));
        assert_eq!(t.voice_participants(v).len(), 1);
        assert!(t.voice_users().contains(&UserId::new(3).unwrap()));
        assert!(!t.voice_users().contains(&UserId::new(4).unwrap()));
        assert!(t.apply(&d(DeltaKind::ChannelRemoved { channel: v })));
        assert!(t.voice_participants(v).is_empty());
        assert!(t.voice_users().is_empty());
        // Another session's removal does not touch this tree.
        let other = Delta {
            session_id: SessionId::new(2).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::ChannelRemoved { channel: c2 },
        };
        assert!(!t.apply(&other));
        assert!(t.apply(&d(DeltaKind::SessionEnded)));
        assert!(t.groups().is_empty());
        assert_eq!(t.session(), None);
    }

    /// A step over a plain list goes to the next wanted place that way,
    /// around the end, and nowhere when none is wanted.
    #[test]
    fn a_step_goes_to_the_next_wanted_place() {
        let list = [1, 2, 3, 4].map(|n| ChannelId::new(n).unwrap());
        let at = |n: usize| Some(list[n]);
        let even = |c: ChannelId| c.get() % 2 == 0;
        assert_eq!(step_in(&list, at(0), 1, even), at(1));
        assert_eq!(step_in(&list, at(3), 1, even), at(1), "around the end");
        assert_eq!(step_in(&list, at(0), -1, even), at(3));
        assert_eq!(step_in(&list, at(0), 1, |_| false), None);
        assert_eq!(step_in(&[], at(0), 1, |_| true), None);
    }
}
