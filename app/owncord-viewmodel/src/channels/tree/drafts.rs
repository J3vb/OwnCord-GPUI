//! A channel being made (UI-109): where it lands, and the tree with it.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/channels/createChannelPreview.ts` and
//! `nextPositionInCategory` of `Client/src/stores/channels.store.ts`.

use std::sync::Arc;

use owncord_client::types::{CategoryId, ChannelKind, ChannelRow};

use super::{ChannelGroup, ChannelTree, GroupKey};
use crate::channels::sidebar_pins::SidebarPins;

/// What the new channel is so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelDraft {
    /// Its name as typed.
    pub name: String,
    /// Its type.
    pub kind: ChannelKind,
    /// Its category.
    pub category: Option<CategoryId>,
}

impl ChannelDraft {
    fn group(&self) -> GroupKey {
        match (self.category, self.kind) {
            (Some(id), _) => GroupKey::Category(id),
            (None, ChannelKind::Voice) => GroupKey::VoiceFallback,
            (None, _) => GroupKey::Uncategorized,
        }
    }
}

impl ChannelTree {
    /// Whether the category `id` is there.
    pub fn has_category(&self, id: CategoryId) -> bool {
        self.categories().iter().any(|c| c.id == id)
            || self.groups.iter().any(|g| g.key == GroupKey::Category(id))
    }

    /// The categories a channel can be put in, by name, in the server's
    /// order: the server's list, and those the channels name. Someone who
    /// was just let to manage them has no list yet.
    pub fn known_categories(&self) -> Vec<(CategoryId, Arc<str>)> {
        let named = |g: ChannelGroup| match (g.key, g.name) {
            (GroupKey::Category(id), Some(name)) => Some((id, name)),
            _ => None,
        };
        let groups = self.managed_sidebar(&SidebarPins::new());
        groups.into_iter().filter_map(named).collect()
    }

    /// The position that puts `draft` last in its group: one past the
    /// highest there, or past every channel's in an empty group.
    pub fn next_position(&self, draft: &ChannelDraft) -> i64 {
        let own = self.groups.iter().find(|g| g.key == draft.group());
        let own = own.and_then(|g| g.channels.iter().map(|c| c.position).max());
        let all = || self.channels.iter().map(|c| c.position).max();
        own.or_else(all).map_or(0, |p| p.saturating_add(1))
    }

    /// The groups in the server's order, with one for `draft`, and where its
    /// row goes: (group, place among its channels).
    pub fn with_draft(&self, draft: &ChannelDraft) -> (Vec<ChannelGroup>, (usize, usize)) {
        let mut groups = self.managed_sidebar(&SidebarPins::new());
        let key = draft.group();
        let group = groups.iter().position(|g| g.key == key).unwrap_or_else(|| {
            // Text without a category comes first, then voice without one.
            let at = match key {
                GroupKey::Uncategorized => 0,
                GroupKey::VoiceFallback => {
                    let loose = |g: &ChannelGroup| g.key == GroupKey::Uncategorized;
                    usize::from(groups.first().is_some_and(loose))
                }
                _ => groups.len(),
            };
            let (name, channels) = (None, Vec::new());
            groups.insert(
                at,
                ChannelGroup {
                    key,
                    name,
                    channels,
                },
            );
            at
        });
        let voice = |c: &&Arc<ChannelRow>| c.kind == ChannelKind::Voice;
        let at = groups.get(group).map_or(0, |g| {
            let texts = g.channels.len() - g.channels.iter().filter(voice).count();
            match draft.kind {
                ChannelKind::Voice => g.channels.len(),
                _ => texts,
            }
        });
        (groups, (group, at))
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{CategoryRow, Delta, DeltaKind, Rev, SessionId};

    use super::super::moves_tests::{cat, tree};
    use super::*;

    fn draft(kind: ChannelKind, category: Option<i64>) -> ChannelDraft {
        ChannelDraft {
            name: "new".into(),
            kind,
            category: category.map(cat),
        }
    }

    /// A new channel lands last among its kind, and its position says so.
    #[test]
    fn a_draft_lands_last_in_its_group() {
        let t = tree();
        let place = |kind, category| {
            let draft = draft(kind, category);
            let (groups, (group, at)) = t.with_draft(&draft);
            (groups[group].key.clone(), at, t.next_position(&draft))
        };
        let a = GroupKey::Category(cat(4));
        assert_eq!(place(ChannelKind::Text, Some(4)), (a.clone(), 3, 10));
        assert_eq!(place(ChannelKind::Voice, Some(4)), (a, 4, 10));
        let loose = GroupKey::Uncategorized;
        assert_eq!(place(ChannelKind::Forum, None), (loose, 1, 1));
        let voice = GroupKey::VoiceFallback;
        assert_eq!(place(ChannelKind::Voice, None), (voice, 1, 3));
    }

    /// Without the server's list the categories are the ones in use; with it
    /// they come in its order, the empty ones too.
    #[test]
    fn the_categories_in_use_are_known_without_a_list() {
        let mut t = tree();
        let known = |t: &ChannelTree| -> Vec<i64> {
            let ids = t.known_categories().into_iter();
            ids.map(|(id, _)| id.get()).collect()
        };
        assert_eq!(known(&t), [4, 5]);
        let row = |id, name: &str, position| {
            Arc::new(CategoryRow {
                id: cat(id),
                name: name.into(),
                position,
            })
        };
        t.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(2),
            kind: DeltaKind::CategoriesChanged {
                categories: Arc::from([row(6, "empty", 0), row(5, "B", 1), row(4, "A", 2)]),
            },
        });
        assert_eq!(known(&t), [6, 5, 4]);
    }

    /// On a server without a channel the groups are made up.
    #[test]
    fn the_first_channel_has_a_group_too() {
        let t = ChannelTree::new();
        for kind in [ChannelKind::Text, ChannelKind::Voice] {
            let draft = draft(kind, None);
            let (groups, at) = t.with_draft(&draft);
            assert_eq!((groups.len(), at), (1, (0, 0)));
            assert_eq!(t.next_position(&draft), 0);
        }
    }
}
