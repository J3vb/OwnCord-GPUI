//! The search above the member list, and the voice room of a member's row.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/members/memberModel.ts` (`memberMatcher`) and
//! `buddies/joinTarget.ts`.

use std::sync::Arc;

use gpui::App;
use owncord_client::types::{ChannelId, SessionId, UserId};
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

use crate::people::groups::MemberGroup;
use crate::{ConnectionBadge, MemberList, ViewModels, now_unix_ms};

/// `text` without case and accents.
fn plain(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    (text.nfd().filter(|c| !is_combining_mark(*c)))
        .collect::<String>()
        .to_lowercase()
}

impl MemberList {
    /// The groups with only the members whose name or username holds
    /// `query`, whatever the case and accents; an @ in front is skipped.
    /// `None` for an empty query.
    pub fn matching(&self, query: &str) -> Option<Arc<[MemberGroup]>> {
        let query = query.trim();
        let needle = plain(query.strip_prefix('@').unwrap_or(query).trim_start());
        if needle.is_empty() {
            return None;
        }
        let hit = |ix: usize| {
            self.members().get(ix).is_some_and(|m| {
                plain(&m.name).contains(&needle) || plain(&m.row.username).contains(&needle)
            })
        };
        let groups = self.groups().iter().filter_map(|g| {
            let entries: Vec<_> = (g.entries.iter())
                .filter(|e| hit(e.index))
                .cloned()
                .collect();
            (!entries.is_empty()).then(|| MemberGroup {
                kind: g.kind.clone(),
                name: g.name.clone(),
                entries,
            })
        });
        Some(groups.collect())
    }
}

impl ViewModels {
    /// Whether a Join on `user`'s row can enter `channel`, the voice channel
    /// they are in: not on the user's own row, nor for the room they are in,
    /// the AFK room, a full one, during a timeout or the new-member wait, or without a connection. A
    /// password is asked after the press.
    pub fn may_join_member(
        &self,
        session: SessionId,
        user: UserId,
        channel: ChannelId,
        cx: &App,
    ) -> bool {
        let servers = self.servers.read(cx);
        let up = (servers.entry(session)).is_some_and(|e| e.badge == ConnectionBadge::Connected);
        let open = self.tree_of(session, cx).is_some_and(|tree| {
            tree.channel(channel).is_some_and(|c| {
                let full = c.voice.max_users > 0
                    && tree.voice_participants(channel).len() >= c.voice.max_users as usize
                    && c.voice.can_moderate != Some(true);
                !c.voice.afk && !full
            })
        });
        open && servers.user(session) != Some(user)
            && self.voice.read(cx).joins_on_click(session, channel, up)
            && self.joining_lock(session, now_unix_ms(), cx).is_none()
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::{Delta, DeltaKind, MemberRow, PresenceRow, Rev, UserStatus};

    use super::*;

    #[test]
    fn a_search_finds_names_without_case_and_accents() {
        let mut list = MemberList::new();
        let member = |id, username: &str, name: &str, status| {
            let mut row = MemberRow::new(UserId::new(id).unwrap(), username);
            row.name = Arc::from(name);
            (Arc::new(row), Arc::new(PresenceRow::new(status)))
        };
        list.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::MembersSnapshot {
                members: Arc::new([
                    member(1, "ren", "Ren\u{e9}e", UserStatus::Online),
                    member(2, "irene", "Zoe", UserStatus::Offline),
                    member(3, "max", "Max", UserStatus::Online),
                ]),
            },
        });
        let found = |q: &str| -> Option<Vec<i64>> {
            let groups = list.matching(q)?;
            let ids = (groups.iter().flat_map(|g| &g.entries))
                .map(|e| list.members()[e.index].user.get());
            Some(ids.collect())
        };
        assert_eq!(found("  "), None);
        assert_eq!(found("@"), None);
        assert_eq!(found("RENE"), Some(vec![1, 2]), "both groups");
        assert_eq!(found("ren\u{e9}e"), Some(vec![1]));
        assert_eq!(found("@max"), Some(vec![3]));
        assert_eq!(found("nobody"), Some(vec![]));
        assert_eq!(list.matching("max").unwrap().len(), 1, "no empty group");
    }
}
