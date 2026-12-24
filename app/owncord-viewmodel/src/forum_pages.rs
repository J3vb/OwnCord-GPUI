//! A forum's post list page by page: its open posts, then its archived ones,
//! in one of two orders and filtered by tag. The posts themselves are the
//! threads the session knows, which the server keeps current while the forum
//! is open; the pages only say how far down that set the list reaches. So a
//! post that gets a reply moves to the top by itself, and one made meanwhile
//! shows without another read.
//!
//! The order and the paging are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/{ForumView,forumModel}.ts`.

use std::collections::HashSet;
use std::sync::Arc;

use owncord_client::types::{
    ChannelId, ForumSort, PostRank, TagId, ThreadPage, ThreadQuery, ThreadRow, has_a_tag,
};

/// Posts per page.
const PAGE: u32 = 25;

/// Most tags to filter by at once: the server takes no more.
pub const MAX_TAG_FILTERS: usize = 5;

/// How the last read went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Read {
    #[default]
    Idle,
    Running,
    Failed,
}

/// What the list says or offers under its posts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForumFoot {
    /// A page is on its way.
    Loading,
    /// The last page did not come; [`ForumPages::retry`] asks for it again.
    Failed,
    /// More posts can be read.
    More,
    /// Every post is shown.
    End,
}

/// How far one half of the list (open or archived) reaches.
#[derive(Debug, Clone, Default)]
struct Reach {
    /// The lowest rank at the end of a page so far.
    last: Option<PostRank>,
    /// The posts its pages named. The server puts one that was reopened, or
    /// lost its last reply, higher than its rank says.
    listed: HashSet<ChannelId>,
    /// It was read to its end.
    whole: bool,
}

impl Reach {
    fn covers(&self, rank: &PostRank, id: ChannelId) -> bool {
        self.whole
            || self.last.as_ref().is_some_and(|last| rank >= last)
            || self.listed.contains(&id)
    }
}

/// The posts a list shows, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForumPosts {
    /// The open ones.
    pub open: Vec<Arc<ThreadRow>>,
    /// The archived ones.
    pub archived: Vec<Arc<ThreadRow>>,
}

/// The order, the filter and the pages of one forum's post list.
#[derive(Debug, Clone)]
pub struct ForumPages {
    sort: ForumSort,
    tags: Vec<TagId>,
    open: Reach,
    archived: Reach,
    /// The next page; `None` once both halves are read to their end.
    next: Option<ThreadQuery>,
    /// The next page starts the list again; what shows stays until it lands.
    again: bool,
    read: Read,
}

impl Default for ForumPages {
    fn default() -> Self {
        Self::new()
    }
}

impl ForumPages {
    /// Nothing read yet, by last activity, without a filter.
    pub fn new() -> Self {
        let mut pages = Self {
            sort: ForumSort::default(),
            tags: Vec::new(),
            open: Reach::default(),
            archived: Reach::default(),
            next: None,
            again: false,
            read: Read::Idle,
        };
        pages.next = Some(pages.query(false, None));
        pages
    }

    /// The order.
    pub fn sort(&self) -> ForumSort {
        self.sort
    }

    /// The tags filtered by; a post with one of them shows.
    pub fn tags(&self) -> &[TagId] {
        &self.tags
    }

    /// Orders the list by `sort` and starts it again. Returns whether that
    /// changed anything.
    pub fn set_sort(&mut self, sort: ForumSort) -> bool {
        let changed = self.sort != sort;
        if changed {
            self.sort = sort;
            self.restart();
        }
        changed
    }

    /// Adds `tag` to the filter or takes it out, and starts the list again.
    /// Returns whether that changed anything: a full filter takes no more.
    pub fn toggle_tag(&mut self, tag: TagId) -> bool {
        match self.tags.iter().position(|t| *t == tag) {
            Some(at) => drop(self.tags.remove(at)),
            None if self.tags.len() >= MAX_TAG_FILTERS => return false,
            None => self.tags.push(tag),
        }
        self.restart();
        true
    }

    /// Takes every tag out of the filter that `keep` does not want. Returns
    /// whether that changed anything.
    pub fn retain_tags(&mut self, keep: impl Fn(TagId) -> bool) -> bool {
        let before = self.tags.len();
        self.tags.retain(|t| keep(*t));
        let changed = self.tags.len() != before;
        if changed {
            self.restart();
        }
        changed
    }

    fn query(&self, archived: bool, before: Option<String>) -> ThreadQuery {
        ThreadQuery {
            archived,
            before,
            sort: self.sort,
            tags: self.tags.clone(),
            limit: Some(PAGE),
        }
    }

    /// Starts from nothing. The caller drops a read that is still running.
    fn restart(&mut self) {
        self.open = Reach::default();
        self.archived = Reach::default();
        self.refresh();
    }

    /// Reads the list again from its first page, because changes were missed
    /// (the connection came back). What shows stays until that page lands.
    /// The caller drops a read that is still running.
    pub fn refresh(&mut self) {
        self.next = Some(self.query(false, None));
        self.again = true;
        self.read = Read::Idle;
    }

    /// Starts the next read. `None` while one runs, after one that failed
    /// (see [`Self::retry`]) and when nothing is left.
    pub fn start(&mut self) -> Option<ThreadQuery> {
        if self.read != Read::Idle {
            return None;
        }
        let query = self.next.clone()?;
        self.read = Read::Running;
        Some(query)
    }

    /// Starts the read that failed again.
    pub fn retry(&mut self) -> Option<ThreadQuery> {
        if self.read == Read::Failed {
            self.read = Read::Idle;
        }
        self.start()
    }

    /// Takes the page the running read brought, `None` when it failed.
    /// Returns whether to read on at once: the first archived posts follow
    /// the last open ones.
    pub fn land(&mut self, page: Option<&ThreadPage>) -> bool {
        let Some(query) = self.next.as_ref().filter(|_| self.read == Read::Running) else {
            return false;
        };
        let archived = query.archived;
        let Some(page) = page else {
            self.read = Read::Failed;
            return false;
        };
        self.read = Read::Idle;
        if std::mem::take(&mut self.again) {
            self.open = Reach::default();
            self.archived = Reach::default();
        }
        let more = page.has_more && !page.next_before.is_empty();
        let last =
            (page.threads.last()).map(|t| PostRank::of(&ThreadRow::from_wire(t, None), self.sort));
        let reach = if archived {
            &mut self.archived
        } else {
            &mut self.open
        };
        reach.last = last.into_iter().chain(reach.last.take()).min();
        reach.listed.extend(page.threads.iter().map(|t| t.id));
        reach.whole = !more;
        self.next = if more {
            Some(self.query(archived, Some(page.next_before.clone())))
        } else {
            (!archived).then(|| self.query(true, None))
        };
        !archived && !more
    }

    /// What goes under the posts.
    pub fn foot(&self) -> ForumFoot {
        match (self.read, &self.next) {
            (Read::Running, _) => ForumFoot::Loading,
            (Read::Failed, _) => ForumFoot::Failed,
            (Read::Idle, Some(_)) => ForumFoot::More,
            (Read::Idle, None) => ForumFoot::End,
        }
    }

    /// The posts of `forum` among the threads `known` that the pages reach.
    pub fn posts(&self, forum: ChannelId, known: &[Arc<ThreadRow>]) -> ForumPosts {
        let mut ranked: Vec<(PostRank, &Arc<ThreadRow>)> = known
            .iter()
            .filter(|t| t.parent == forum && has_a_tag(t, &self.tags))
            .map(|t| (PostRank::of(t, self.sort), t))
            .filter(|(rank, t)| {
                let reach = if t.archived {
                    &self.archived
                } else {
                    &self.open
                };
                reach.covers(rank, t.id)
            })
            .collect();
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let mut posts = ForumPosts::default();
        for (_, t) in ranked {
            let half = if t.archived {
                &mut posts.archived
            } else {
                &mut posts.open
            };
            half.push(Arc::clone(t));
        }
        posts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A post made as number `id`, with its last reply in minute `at`.
    fn post(id: i64, at: u32, archived: bool, tags: &[i64]) -> serde_json::Value {
        serde_json::json!({
            "id": id, "parent_id": 9, "name": "p", "starter_message_id": null,
            "archived": archived, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 1, "created_at": "2026-12-19T10:00:00Z",
            "last_message_at": format!("2026-12-19T11:{at:02}:00Z"),
            "post": { "tag_ids": tags }
        })
    }

    fn page(posts: &[serde_json::Value], next: &str) -> ThreadPage {
        serde_json::from_value(serde_json::json!({
            "threads": posts, "has_more": !next.is_empty(), "next_before": next
        }))
        .unwrap()
    }

    fn known(posts: &[serde_json::Value]) -> Vec<Arc<ThreadRow>> {
        (page(posts, "").threads.iter())
            .map(|t| Arc::new(ThreadRow::from_wire(t, None)))
            .collect()
    }

    fn shown(p: &ForumPages, known: &[Arc<ThreadRow>]) -> (Vec<i64>, Vec<i64>) {
        let ids = |l: &[Arc<ThreadRow>]| l.iter().map(|t| t.id.get()).collect();
        let posts = p.posts(ChannelId::new(9).unwrap(), known);
        (ids(&posts.open), ids(&posts.archived))
    }

    fn tag(n: i64) -> TagId {
        TagId::new(n).unwrap()
    }

    #[test]
    fn the_list_reaches_as_far_as_its_pages() {
        let all = [
            post(1, 30, false, &[]),
            post(2, 20, false, &[]),
            post(3, 10, false, &[]),
            post(4, 25, true, &[]),
        ];
        let set = known(&all);
        let mut p = ForumPages::new();
        assert_eq!(shown(&p, &set), (vec![], vec![]));
        let first = p.start().unwrap();
        assert_eq!((first.archived, first.limit), (false, Some(25)));
        assert_eq!(p.start(), None, "one read at a time");
        assert!(!p.land(Some(&page(&all[..2], "c"))));
        assert_eq!(shown(&p, &set), (vec![1, 2], vec![]), "3 is on page two");
        assert_eq!(p.foot(), ForumFoot::More);
        assert_eq!(p.start().unwrap().before.as_deref(), Some("c"));
        assert!(p.land(Some(&page(&all[2..3], ""))), "on to the archived");
        assert!(p.start().unwrap().archived);
        assert!(!p.land(Some(&page(&all[3..], ""))));
        assert_eq!(shown(&p, &set), (vec![1, 2, 3], vec![4]));
        assert_eq!((p.foot(), p.start()), (ForumFoot::End, None));
    }

    /// A live change needs no page: a reply lifts a post into the list, a new
    /// post shows, an archived one changes halves.
    #[test]
    fn live_changes_move_posts_without_a_read() {
        let mut p = ForumPages::new();
        p.start();
        p.land(Some(&page(
            &[post(1, 30, false, &[]), post(2, 20, false, &[])],
            "c",
        )));
        let set = known(&[
            post(1, 30, false, &[]),
            post(2, 20, true, &[]),
            post(3, 40, false, &[]),
            post(4, 5, false, &[]),
        ]);
        assert_eq!(shown(&p, &set), (vec![3, 1], vec![]));
    }

    /// The server lists a reopened post on top although its last reply is
    /// old: it shows at once, and stays when the next page lands.
    #[test]
    fn a_reopened_post_shows_with_its_page() {
        let all = [
            post(9, 1, false, &[]),
            post(1, 30, false, &[]),
            post(2, 20, false, &[]),
        ];
        let set = known(&all);
        let mut p = ForumPages::new();
        p.start();
        p.land(Some(&page(&all[..2], "c")));
        assert_eq!(shown(&p, &set).0, [1, 9]);
        p.start();
        p.land(Some(&page(&all[2..], "d")));
        assert_eq!(shown(&p, &set).0, [1, 2, 9]);
        // Last on its page, it takes nothing back that showed.
        let mut p = ForumPages::new();
        p.start();
        p.land(Some(&page(&all[..1], "c")));
        p.start();
        p.land(Some(&page(&all[1..2], "d")));
        assert_eq!(shown(&p, &set).0, [1, 2, 9]);
    }

    #[test]
    fn a_failed_page_waits_for_retry() {
        let mut p = ForumPages::new();
        let first = p.start();
        assert!(!p.land(None));
        assert_eq!((p.foot(), p.start()), (ForumFoot::Failed, None));
        assert_eq!(p.retry(), first);
    }

    #[test]
    fn a_refresh_keeps_the_posts_until_its_page_lands() {
        let all = [post(1, 30, false, &[]), post(2, 20, false, &[])];
        let set = known(&all);
        let mut p = ForumPages::new();
        p.start();
        p.land(Some(&page(&all[..1], "c")));
        p.start();
        p.land(Some(&page(&all[1..], "")));
        p.start();
        p.refresh();
        assert_eq!(shown(&p, &set).0, [1, 2]);
        assert_eq!(p.start().unwrap().before, None);
        assert!(!p.land(None));
        assert_eq!(shown(&p, &set).0, [1, 2], "a failed one too");
        p.retry();
        p.land(Some(&page(&all[..1], "c")));
        assert_eq!(shown(&p, &set).0, [1]);
    }

    #[test]
    fn order_and_tags_start_the_list_again() {
        let all = [post(1, 30, false, &[5]), post(2, 20, false, &[6])];
        let set = known(&all);
        let mut p = ForumPages::new();
        p.start();
        p.land(Some(&page(&all, "")));
        assert!(!p.set_sort(ForumSort::Activity));
        assert!(p.set_sort(ForumSort::Created));
        assert_eq!(
            shown(&p, &set).0,
            [0_i64; 0],
            "the old order's reach is no guide"
        );
        p.start();
        p.land(Some(&page(&all, "")));
        assert_eq!(shown(&p, &set).0, [2, 1]);

        assert!(p.toggle_tag(tag(5)));
        assert_eq!(p.start().unwrap().tags, [tag(5)]);
        p.land(Some(&page(&all[..1], "")));
        assert_eq!(shown(&p, &set).0, [1]);
        for n in 10..14 {
            assert!(p.toggle_tag(tag(n)));
        }
        assert!(!p.toggle_tag(tag(14)), "five at most");
        assert!(p.retain_tags(|t| t == tag(5)));
        assert!(!p.retain_tags(|t| t == tag(5)));
        assert!(p.toggle_tag(tag(5)));
        assert!(p.tags().is_empty());
    }
}
