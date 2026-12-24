//! A post list read page by page, and the posts it shows to be gone.

use std::collections::HashSet;

use owncord_proto::ChannelId;
use owncord_proto::payloads::ThreadPage;

use super::{ThreadRow, Threads};
use crate::delta::DeltaKind;
use crate::forums::{PostRank, has_a_tag};
use crate::history::ThreadQuery;

/// A post list read page by page.
#[derive(Debug)]
pub(super) struct Walk {
    parent: ChannelId,
    /// Its first page.
    query: ThreadQuery,
    /// [`Threads::mark`] when that was asked for.
    since: u64,
    /// Every post its pages named so far.
    listed: HashSet<i64>,
    /// Where the next page starts.
    next: String,
}

impl Walk {
    /// Whether `query` reads the page after the last one.
    fn goes_on(&self, parent: ChannelId, query: &ThreadQuery) -> bool {
        let first = ThreadQuery {
            before: None,
            ..query.clone()
        };
        self.parent == parent
            && self.query == first
            && !self.next.is_empty()
            && query.before.as_deref() == Some(&self.next)
    }
}

impl Threads {
    /// The pages of `parent`'s post list read so far (this one from `since`
    /// on) name every post down to the last one: a known post that should be
    /// among them and is not was deleted, archived or reopened while nothing
    /// was listening, and is dropped. One the viewer follows stays: its own
    /// frames keep it right. So does `open`, the one being read, and the
    /// answer is whether it is missing.
    pub fn drop_missing(
        &mut self,
        parent: ChannelId,
        query: &ThreadQuery,
        page: &ThreadPage,
        since: u64,
        open: Option<ChannelId>,
    ) -> (Vec<DeltaKind>, bool) {
        let walk = match self.walk.take() {
            _ if query.before.is_none() => Some(Walk {
                parent,
                query: query.clone(),
                since,
                listed: HashSet::new(),
                next: String::new(),
            }),
            // A page of a list that was started again says nothing.
            walk => walk.filter(|w| w.goes_on(parent, query)),
        };
        let Some(mut walk) = walk else {
            return (Vec::new(), false);
        };
        walk.listed.extend(page.threads.iter().map(|t| t.id.get()));
        walk.listed.extend(page.threads.skipped_ids());
        walk.next.clone_from(&page.next_before);
        let walk = self.walk.insert(walk);
        let since = walk.since;
        let floor = (page.threads.last().filter(|_| page.has_more))
            .map(|t| PostRank::of(&ThreadRow::from_wire(t, None), query.sort));
        if page.has_more && floor.is_none() {
            return (Vec::new(), false);
        }
        let mut gone: Vec<ChannelId> = (self.by_id.values())
            .filter(|t| t.parent == parent && t.archived == query.archived)
            .filter(|t| t.following != Some(true) && has_a_tag(t, &query.tags))
            .filter(|t| (floor.as_ref()).is_none_or(|f| PostRank::of(t, query.sort) > *f))
            .filter(|t| !walk.listed.contains(&t.id.get()))
            .map(|t| t.id)
            .collect();
        gone.retain(|id| !self.changed_since(*id, since));
        let named = gone.len();
        gone.retain(|id| Some(*id) != open);
        let missing = gone.len() < named;
        let mut out = Vec::new();
        for id in gone {
            out = self.forget(id).1;
        }
        (out, missing)
    }
}
