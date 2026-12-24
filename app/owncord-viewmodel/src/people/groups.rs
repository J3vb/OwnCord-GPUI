//! The member list's groups (design UI-13): one group per hoisted role for
//! present members, then ONLINE, then OFFLINE. Rules as the current client
//! (`Client/src/features/members/memberModel.ts` in J3vb/OwnCord): a member
//! goes to their highest-position hoisted role; online members with no
//! hoisted role go to ONLINE; offline and invisible members go to OFFLINE
//! whatever their roles. A name takes the colour of the highest-position
//! role the member holds that has one, in every group.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{RoleId, RoleRow};

use crate::people::members::Member;

/// Which group.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GroupKind {
    /// A hoisted role from the role list.
    Role(RoleId),
    /// A role the member's row names but the role list lacks (deleted
    /// mid-session, or an older server without role ids); lower-case name.
    Unlisted(Arc<str>),
    /// Present members with no hoisted role.
    Online,
    /// Offline and invisible members.
    Offline,
}

impl GroupKind {
    /// The id a folded group is saved under, beside those of the sidebar's
    /// ([`crate::GroupKey::id`]).
    pub(crate) fn id(&self) -> String {
        match self {
            Self::Role(id) => format!("members:role:{id}"),
            Self::Unlisted(name) => format!("members:name:{name}"),
            Self::Online => "members:online".to_owned(),
            Self::Offline => "members:offline".to_owned(),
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
    /// The role's name for a role group; `None` for ONLINE and OFFLINE.
    pub name: Option<Arc<str>>,
    /// Members, in name order.
    pub entries: Vec<GroupEntry>,
}

struct Facts<'a> {
    role: &'a RoleRow,
    /// Higher ranks first.
    rank: (i64, std::cmp::Reverse<usize>),
}

/// Groups `members` (already in name order) by `roles`.
pub fn group(members: &[Member], roles: &[Arc<RoleRow>]) -> Vec<MemberGroup> {
    let facts: HashMap<RoleId, Facts<'_>> = roles
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                r.id,
                Facts {
                    role: r,
                    rank: (r.position, std::cmp::Reverse(i)),
                },
            )
        })
        .collect();
    let by_name: HashMap<String, RoleId> = roles
        .iter()
        .map(|r| (r.name.to_lowercase(), r.id))
        .collect();

    let mut by_role: HashMap<RoleId, Vec<GroupEntry>> = HashMap::new();
    let mut unlisted: Vec<(Arc<str>, Vec<GroupEntry>)> = Vec::new();
    let mut online = Vec::new();
    let mut offline = Vec::new();

    for (index, m) in members.iter().enumerate() {
        let mut held: Vec<&Facts<'_>> = m
            .row
            .role_ids
            .iter()
            .filter_map(|id| facts.get(id))
            .collect();
        let mut unlisted_name = None;
        if held.is_empty() {
            // No role id resolves: the row's top role name decides.
            let top = m.row.top_role.to_lowercase();
            match by_name.get(&top).and_then(|id| facts.get(id)) {
                Some(f) => held.push(f),
                None if !top.is_empty() => unlisted_name = Some(top),
                None => {}
            }
        }
        let color = held
            .iter()
            .filter(|f| f.role.color.is_some())
            .max_by_key(|f| f.rank)
            .and_then(|f| f.role.color.clone());
        let entry = GroupEntry { index, color };
        if !m.status().is_present() {
            offline.push(entry);
        } else if let Some(name) = unlisted_name {
            match unlisted.iter_mut().find(|(n, _)| **n == *name) {
                Some((_, v)) => v.push(entry),
                None => unlisted.push((Arc::from(name), vec![entry])),
            }
        } else if let Some(top) = held.iter().filter(|f| f.role.hoist).max_by_key(|f| f.rank) {
            by_role.entry(top.role.id).or_default().push(entry);
        } else {
            online.push(entry);
        }
    }

    let mut order: Vec<&Facts<'_>> = facts.values().collect();
    order.sort_by_key(|f| std::cmp::Reverse(f.rank));
    let mut out: Vec<MemberGroup> = order
        .into_iter()
        .filter_map(|f| {
            by_role.remove(&f.role.id).map(|entries| MemberGroup {
                kind: GroupKind::Role(f.role.id),
                name: Some(Arc::clone(&f.role.name)),
                entries,
            })
        })
        .collect();
    unlisted.sort_by(|a, b| a.0.cmp(&b.0));
    out.extend(unlisted.into_iter().map(|(name, entries)| MemberGroup {
        kind: GroupKind::Unlisted(Arc::clone(&name)),
        name: Some(name),
        entries,
    }));
    for (kind, entries) in [(GroupKind::Online, online), (GroupKind::Offline, offline)] {
        if !entries.is_empty() {
            out.push(MemberGroup {
                kind,
                name: None,
                entries,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests;
