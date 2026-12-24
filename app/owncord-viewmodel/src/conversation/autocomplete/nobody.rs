//! The start of a name that nobody has. After "@alice " each key asks whether
//! a name goes on that way, for the rest of the sentence.

use std::cell::RefCell;

use super::{MentionSource, mention_matches};
use crate::Revision;

/// The query that last matched nobody, in lower case, and the members and
/// roles it was asked of. One that goes on from there matches nobody either.
#[derive(Debug, Default)]
pub struct Nobody(RefCell<Option<(Revision, String)>>);

impl Nobody {
    /// [`mention_matches`]. `rev` tells whether the members and roles of `src`
    /// are still those of the last time
    /// ([`MemberList::rows_rev`](crate::people::members::MemberList::rows_rev)).
    pub fn matches(&self, query: &str, src: &MentionSource<'_>, rev: Revision) -> bool {
        let lower = query.to_lowercase();
        let known = (self.0.borrow().as_ref())
            .is_some_and(|(at, nobody)| *at == rev && lower.starts_with(nobody.as_str()));
        if known {
            return false;
        }
        let found = mention_matches(query, src);
        if !found {
            *self.0.borrow_mut() = Some((rev, lower));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{MemberRow, PresenceRow, UserId, UserStatus};

    use super::*;
    use crate::people::members::Member;

    /// The second list has a match that is not looked at: the answer is known.
    /// Edge cases: a member who came since, and a shorter query, are.
    #[test]
    fn what_goes_on_from_nobodys_name_is_not_searched() {
        let member = |id, name| {
            let row = Arc::new(MemberRow::new(UserId::new(id).unwrap(), name));
            Member::new(&row, Arc::new(PresenceRow::new(UserStatus::Online)))
        };
        let (few, more) = ([member(1, "Alice")], [member(2, "Alice are you")]);
        let src = |members| MentionSource {
            members,
            roles: &[],
            my_roles: &[],
            recent_authors: &[],
            me: None,
        };
        let mut rev = Revision::default();
        rev.bump();
        let nobody = Nobody::default();
        assert!(!nobody.matches("alice ", &src(&few), rev));
        assert!(!nobody.matches("Alice are", &src(&more), rev), "known");
        assert!(nobody.matches("alice", &src(&few), rev));
        assert!(!nobody.matches("alice a", &src(&few), rev), "still known");
        rev.bump();
        assert!(nobody.matches("alice are", &src(&more), rev));
    }
}
