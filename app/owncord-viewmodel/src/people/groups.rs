//! The groups of the Buddies column (design UI-13): who plays a game, who is
//! online, away or not to be disturbed, and who is offline. The rules are
//! those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/members/buddies/activityGroups.ts`: only a game puts
//! somebody in the first group, whatever their status, and an invisible
//! member is offline. A name takes the colour of the highest-position role
//! the member holds that has one, in every group.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{RoleId, RoleRow, UserStatus};

use crate::people::members::Member;

/// Which group, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupKind {
    /// Present and in a game.
    InGame,
    /// Online.
    Online,
    /// Idle.
    Away,
    /// Do not disturb.
    Dnd,
    /// Offline and invisible members.
    Offline,
}

impl GroupKind {
    const ALL: [Self; 5] = [
        Self::InGame,
        Self::Online,
        Self::Away,
        Self::Dnd,
        Self::Offline,
    ];

    /// The group `member` belongs in.
    fn of(member: &Member) -> Self {
        match member.status() {
            UserStatus::Offline | UserStatus::Invisible => Self::Offline,
            _ if member.presence.activity.is_some() => Self::InGame,
            UserStatus::Idle => Self::Away,
            UserStatus::Dnd => Self::Dnd,
            _ => Self::Online,
        }
    }

    /// The id a folded group is saved under, beside those of the sidebar's
    /// ([`crate::GroupKey::id`]).
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::InGame => "members:game",
            Self::Online => "members:online",
            Self::Away => "members:away",
            Self::Dnd => "members:dnd",
            Self::Offline => "members:offline",
        }
    }
}

/// One member in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupEntry {
    /// Index into [`crate::MemberList::members`].
    pub index: usize,
    /// Name colour (`#rrggbb`), `None` for the theme's member colour.
    pub color: Option<Arc<str>>,
}

/// One group of the list, in display order. Empty groups are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberGroup {
    /// Which group.
    pub kind: GroupKind,
    /// Members, in name order.
    pub entries: Vec<GroupEntry>,
}

/// The colour of a name by the roles its member holds.
struct Colors<'a> {
    /// Every role with its rank, higher ranks first.
    by_id: HashMap<RoleId, (Rank, &'a RoleRow)>,
    by_name: HashMap<String, RoleId>,
}

type Rank = (i64, std::cmp::Reverse<usize>);

impl<'a> Colors<'a> {
    fn new(roles: &'a [Arc<RoleRow>]) -> Self {
        let ranked = roles.iter().enumerate();
        Self {
            by_id: ranked
                .map(|(i, r)| (r.id, ((r.position, std::cmp::Reverse(i)), &**r)))
                .collect(),
            by_name: (roles.iter())
                .map(|r| (r.name.to_lowercase(), r.id))
                .collect(),
        }
    }

    fn of(&self, m: &Member) -> Option<Arc<str>> {
        let ids = m.row.role_ids.iter();
        let mut held: Vec<_> = ids.filter_map(|id| self.by_id.get(id)).collect();
        if held.is_empty() {
            // No role id resolves (an older server, or a role deleted
            // meanwhile): the row's top role name decides.
            let top = self.by_name.get(&m.row.top_role.to_lowercase());
            held.extend(top.and_then(|id| self.by_id.get(id)));
        }
        let colored = held.into_iter().filter(|(_, role)| role.color.is_some());
        let (_, role) = colored.max_by_key(|(rank, _)| *rank)?;
        role.color.clone()
    }
}

/// Groups `members` (already in name order), with the colours of `roles`.
pub fn group(members: &[Member], roles: &[Arc<RoleRow>]) -> Vec<MemberGroup> {
    let colors = Colors::new(roles);
    let mut groups = GroupKind::ALL.map(|kind| MemberGroup {
        kind,
        entries: Vec::new(),
    });
    for (index, m) in members.iter().enumerate() {
        let kind = GroupKind::of(m);
        if let Some(group) = groups.iter_mut().find(|g| g.kind == kind) {
            let color = colors.of(m);
            group.entries.push(GroupEntry { index, color });
        }
    }
    let shown = groups.into_iter().filter(|g| !g.entries.is_empty());
    shown.collect()
}

#[cfg(test)]
mod tests;
