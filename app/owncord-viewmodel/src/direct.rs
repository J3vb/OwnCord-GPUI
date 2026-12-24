//! The open DMs per session (design UI-12): the Direct panel's Chats list,
//! the tab row and the popup header read their rows here. Core sends the
//! whole list, most recent first, on every change.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, Delta, DeltaKind, DmRow, SessionId};

/// One DM as the Direct panel and the tabs show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmEntry {
    /// Core's row: peers, preview, last message time.
    pub row: Arc<DmRow>,
    /// The name to show: a group's name, else the others' names, else what
    /// an empty group is called.
    pub title: Arc<str>,
}

impl DmEntry {
    fn new(row: &Arc<DmRow>, empty_group: &Arc<str>) -> Self {
        Self {
            row: Arc::clone(row),
            title: title_of(row).unwrap_or_else(|| Arc::clone(empty_group)),
        }
    }

    /// Whether the conversation answers to `query`: part of its title or of
    /// any member's nickname or handle, in any letter case.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        let hit = |name: &str| name.to_lowercase().contains(&query);
        query.is_empty()
            || hit(&self.title)
            || self
                .row
                .peers
                .iter()
                .any(|p| hit(&p.username) || hit(&p.display_name))
    }

    /// The DM's channel id.
    pub fn id(&self) -> ChannelId {
        self.row.id
    }
}

/// A group's name, else each other member's nickname or handle, joined
/// with ", " (as the current client names a DM). `None` for a group everyone
/// else left.
fn title_of(row: &DmRow) -> Option<Arc<str>> {
    if !row.name.is_empty() {
        return Some(Arc::clone(&row.name));
    }
    let names: Vec<&str> = row
        .peers
        .iter()
        .map(|p| {
            if p.display_name.is_empty() {
                &*p.username
            } else {
                &*p.display_name
            }
        })
        .collect();
    (!names.is_empty() || !row.is_group).then(|| Arc::from(names.join(", ")))
}

/// The open DMs, by session.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DirectMessages {
    sessions: HashMap<SessionId, Arc<[DmEntry]>>,
    empty_group: Arc<str>,
}

impl DirectMessages {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// What a group without a name is called when everyone else left it.
    pub fn call_empty_groups(&mut self, name: Arc<str>) {
        self.empty_group = name;
    }

    /// `session`'s open DMs, most recent first.
    pub fn entries(&self, session: SessionId) -> &[DmEntry] {
        self.sessions.get(&session).map_or(&[], |e| e)
    }

    /// One DM of `session`.
    pub fn entry(&self, session: SessionId, channel: ChannelId) -> Option<&DmEntry> {
        self.entries(session).iter().find(|e| e.id() == channel)
    }

    /// Whether `channel` is an open DM of `session`.
    pub fn is_dm(&self, session: SessionId, channel: ChannelId) -> bool {
        self.entry(session, channel).is_some()
    }

    /// Applies `delta`; returns whether anything changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::DmsChanged { dms } => {
                let next: Arc<[DmEntry]> = (dms.iter())
                    .map(|dm| DmEntry::new(dm, &self.empty_group))
                    .collect();
                if self.sessions.get(&session) == Some(&next) {
                    return false;
                }
                self.sessions.insert(session, next);
                true
            }
            DeltaKind::SessionEnded => self.sessions.remove(&session).is_some(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{DmPeer, Rev, UserId, UserStatus};

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn peer(id: i64, user: &str, nick: &str) -> DmPeer {
        DmPeer {
            id: UserId::new(id).unwrap(),
            username: Arc::from(user),
            display_name: Arc::from(nick),
            avatar: Arc::from(""),
            status: UserStatus::Online,
        }
    }

    fn dm(id: i64, name: &str, peers: Vec<DmPeer>) -> Arc<DmRow> {
        Arc::new(DmRow {
            id: ChannelId::new(id).unwrap(),
            name: Arc::from(name),
            is_group: peers.len() > 1,
            peers: peers.into(),
            owner: None,
            icon: Arc::from(""),
            last_message: None,
            last_author: None,
            preview: owncord_client::types::rich_of(""),
            last_at: Arc::from(""),
        })
    }

    fn changed(session: SessionId, dms: Vec<Arc<DmRow>>) -> Delta {
        Delta {
            session_id: session,
            rev: Rev::default(),
            kind: DeltaKind::DmsChanged { dms: dms.into() },
        }
    }

    #[test]
    fn titles_and_order_follow_core_and_an_ended_session_forgets() {
        let mut d = DirectMessages::new();
        d.call_empty_groups(Arc::from("Nobody here"));
        let mut left = (*dm(4, "", Vec::new())).clone();
        left.is_group = true;
        let rows = vec![
            dm(2, "", vec![peer(5, "ann", "Annie")]),
            dm(1, "", vec![peer(6, "bob", ""), peer(7, "cy", "Cy")]),
            dm(3, "Trip", vec![peer(6, "bob", "")]),
            Arc::new(left),
        ];
        assert!(d.apply(&changed(s(1), rows.clone())));
        assert!(!d.apply(&changed(s(1), rows)), "the same list is no change");
        let titles: Vec<&str> = d.entries(s(1)).iter().map(|e| &*e.title).collect();
        assert_eq!(titles, ["Annie", "bob, Cy", "Trip", "Nobody here"]);
        assert!(d.is_dm(s(1), ChannelId::new(3).unwrap()));
        assert!(d.entries(s(2)).is_empty());
        assert!(d.apply(&Delta {
            session_id: s(1),
            rev: Rev::default(),
            kind: DeltaKind::SessionEnded,
        }));
        assert!(d.entries(s(1)).is_empty());
    }
}
