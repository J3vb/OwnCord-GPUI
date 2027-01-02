//! A channel's threads page by page (UI-80): its open ones, the newest
//! activity first, then its archived ones. What to read next, what the last
//! read brought and how it ended; the reading itself is the view's.
//!
//! The order and the paging are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/threads/ThreadList.ts`.

use std::collections::HashSet;
use std::sync::Arc;

use owncord_client::types::{ChannelId, ThreadPage, ThreadQuery, ThreadRow};

/// How the last read went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Read {
    #[default]
    Idle,
    Running,
    Failed,
}

/// What the list says or offers under its threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagesFoot {
    /// A page is on its way.
    Loading,
    /// The last page did not come; the next read asks for it again.
    Failed,
    /// More threads of the group shown last.
    More,
    /// The open threads are all shown; the archived ones are not read yet.
    Archived,
    /// The channel has no threads at all.
    Empty,
    /// Everything is shown.
    End,
}

/// The pages of one channel's thread list.
#[derive(Debug, Clone, Default)]
pub struct ThreadPages {
    open: Vec<Arc<ThreadRow>>,
    archived: Vec<Arc<ThreadRow>>,
    seen: HashSet<ChannelId>,
    /// The next page; `None` once both groups are read to their end.
    next: Option<ThreadQuery>,
    read: Read,
}

impl ThreadPages {
    /// Nothing read yet: the first page of the open threads is next.
    pub fn new() -> Self {
        Self {
            next: Some(ThreadQuery::default()),
            ..Self::default()
        }
    }

    /// The open threads read so far.
    pub fn open(&self) -> &[Arc<ThreadRow>] {
        &self.open
    }

    /// The archived threads read so far.
    pub fn archived(&self) -> &[Arc<ThreadRow>] {
        &self.archived
    }

    /// Starts the next read, or the failed one again. `None` while one runs
    /// or when nothing is left.
    pub fn start(&mut self) -> Option<ThreadQuery> {
        if self.read == Read::Running {
            return None;
        }
        let query = self.next.clone()?;
        self.read = Read::Running;
        Some(query)
    }

    /// Takes the page the running read brought, `None` when it failed.
    /// Returns whether to read on at once: a channel without open threads
    /// goes straight to its archived ones.
    pub fn land(&mut self, page: Option<ThreadPage>) -> bool {
        let Some(query) = self.next.as_ref().filter(|_| self.read == Read::Running) else {
            return false;
        };
        let archived = query.archived;
        let asked = query.before.clone();
        let Some(page) = page else {
            self.read = Read::Failed;
            return false;
        };
        self.read = Read::Idle;
        let group = if archived {
            &mut self.archived
        } else {
            &mut self.open
        };
        // A thread that moved between two reads comes a second time.
        group.extend(
            (page.threads.iter())
                .filter(|t| self.seen.insert(t.id))
                .map(|t| Arc::new(ThreadRow::from_wire(t, None))),
        );
        // A cursor that stands still would ask for ever.
        let stands = asked.as_ref() == Some(&page.next_before);
        self.next = if page.has_more && !page.next_before.is_empty() && !stands {
            Some(ThreadQuery {
                archived,
                before: Some(page.next_before),
                ..ThreadQuery::default()
            })
        } else {
            (!archived).then_some(ThreadQuery {
                archived: true,
                ..ThreadQuery::default()
            })
        };
        !archived && self.open.is_empty() && self.next.is_some()
    }

    /// What goes under the threads.
    pub fn foot(&self) -> PagesFoot {
        match (self.read, &self.next) {
            (Read::Running, _) => PagesFoot::Loading,
            (Read::Failed, _) => PagesFoot::Failed,
            (Read::Idle, Some(q)) if q.archived && q.before.is_none() => PagesFoot::Archived,
            (Read::Idle, Some(_)) => PagesFoot::More,
            (Read::Idle, None) if self.open.is_empty() && self.archived.is_empty() => {
                PagesFoot::Empty
            }
            (Read::Idle, None) => PagesFoot::End,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(ids: &[i64], next: &str) -> Option<ThreadPage> {
        let threads: Vec<_> = (ids.iter())
            .map(|id| {
                serde_json::json!({
                    "id": id, "parent_id": 1, "name": "t", "starter_message_id": null,
                    "archived": false, "locked": false, "auto_archive_minutes": 1440,
                    "message_count": 0, "created_at": "2026-12-19T10:00:00Z"
                })
            })
            .collect();
        let page = serde_json::json!({
            "threads": threads, "has_more": !next.is_empty(), "next_before": next
        });
        Some(serde_json::from_value(page).unwrap())
    }

    fn query(archived: bool, before: Option<&str>) -> Option<ThreadQuery> {
        Some(ThreadQuery {
            archived,
            before: before.map(Into::into),
            ..ThreadQuery::default()
        })
    }

    fn ids(rows: &[Arc<ThreadRow>]) -> Vec<i64> {
        rows.iter().map(|t| t.id.get()).collect()
    }

    #[test]
    fn open_threads_come_page_by_page_and_then_the_archived_ones() {
        let mut p = ThreadPages::new();
        assert_eq!(p.start(), query(false, None));
        assert_eq!(p.start(), None, "one read at a time");
        assert_eq!(p.foot(), PagesFoot::Loading);
        assert!(!p.land(page(&[3, 2], "c1")));
        assert_eq!(p.foot(), PagesFoot::More);
        assert_eq!(p.start(), query(false, Some("c1")));
        assert!(!p.land(page(&[1], "")));
        assert_eq!(p.foot(), PagesFoot::Archived);
        assert_eq!(p.start(), query(true, None));
        assert!(!p.land(page(&[9], "")));
        assert_eq!(p.foot(), PagesFoot::End);
        assert_eq!(p.start(), None);
        assert_eq!((ids(p.open()), ids(p.archived())), (vec![3, 2, 1], vec![9]));
    }

    #[test]
    fn no_open_threads_reads_on_to_the_archived_ones() {
        let mut p = ThreadPages::new();
        p.start();
        assert!(p.land(page(&[], "")), "reads on at once");
        assert_eq!(p.start(), query(true, None));
        assert!(!p.land(page(&[], "")));
        assert_eq!(p.foot(), PagesFoot::Empty);
    }

    #[test]
    fn a_failed_page_keeps_the_rows_and_is_asked_again() {
        let mut p = ThreadPages::new();
        p.start();
        p.land(page(&[3], "c1"));
        p.start();
        assert!(!p.land(None));
        assert_eq!(p.foot(), PagesFoot::Failed);
        assert_eq!(ids(p.open()), [3]);
        assert_eq!(p.start(), query(false, Some("c1")), "the same page");
        p.land(page(&[2], ""));
        assert_eq!(ids(p.open()), [3, 2]);
    }

    #[test]
    fn a_thread_that_moved_between_two_pages_shows_once() {
        let mut p = ThreadPages::new();
        p.start();
        p.land(page(&[3, 2], ""));
        p.start();
        p.land(page(&[2, 1], ""));
        assert_eq!((ids(p.open()), ids(p.archived())), (vec![3, 2], vec![1]));
    }
    /// Edge case: a server that names the same page as the next one is not
    /// asked for ever; what it gave stays.
    #[test]
    fn a_cursor_that_stands_still_ends_its_group() {
        let mut p = ThreadPages::new();
        for archived in [false, true] {
            assert_eq!(p.start(), query(archived, None));
            p.land(page(&[3 + i64::from(archived)], "c1"));
            assert_eq!(p.start(), query(archived, Some("c1")));
            p.land(page(&[1 + i64::from(archived)], "c1"));
        }
        assert_eq!((p.foot(), p.start()), (PagesFoot::End, None));
        assert_eq!((ids(p.open()), ids(p.archived())), (vec![3, 1], vec![4, 2]));
    }
}
