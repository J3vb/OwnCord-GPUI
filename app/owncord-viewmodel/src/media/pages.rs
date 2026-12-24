//! The files posted in a channel, page by page (UI-98): the filters, what to
//! read next, how the last read ended and the rows to draw. The reading
//! itself is the view's.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/messaging/ChannelMediaGallery.ts`.

use std::collections::HashSet;
use std::sync::Arc;

use jiff::civil::Date;
use jiff::tz::TimeZone;
use owncord_client::channel_media::{
    ChannelMediaItem, ChannelMediaMonth, ChannelMediaPage, MediaKind, MediaOrder, MediaQuery,
};
use owncord_client::types::UserId;

use crate::time::local_time;
use crate::time::server::parse_server_time;

/// How the last read went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Read {
    #[default]
    Idle,
    Running,
    Failed,
}

/// What stands under the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFoot {
    /// The first page is on its way.
    Loading,
    /// The last page did not come; the next read asks for it again.
    Failed,
    /// The channel has none of this kind.
    Empty,
    /// None match the filters.
    NoMatch,
    /// Nothing: more come by themselves, or all are shown.
    None,
}

/// A row of the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MediaRow {
    /// A month's heading (`YYYY-MM`, empty when a time cannot be read), and
    /// the item it starts at.
    Month(String, usize),
    /// Items next to each other: a row of pictures, or one file.
    Items(usize, usize),
}

/// The files of one channel under the filters picked.
#[derive(Debug, Clone, Default)]
pub struct MediaPages {
    query: MediaQuery,
    /// Every file read so far.
    read_items: Vec<Arc<ChannelMediaItem>>,
    /// The people whose files are left out.
    without: Vec<UserId>,
    /// The files shown: those of everybody else.
    items: Vec<Arc<ChannelMediaItem>>,
    seen: HashSet<String>,
    months: Vec<ChannelMediaMonth>,
    more: bool,
    read: Read,
}

impl MediaPages {
    /// Nothing read yet, with months counted in `tz`.
    pub fn new(tz: &TimeZone) -> Self {
        Self {
            query: MediaQuery {
                tz: tz.iana_name().unwrap_or_default().to_owned(),
                ..MediaQuery::default()
            },
            more: true,
            ..Self::default()
        }
    }

    /// The filters as they stand.
    pub fn query(&self) -> &MediaQuery {
        &self.query
    }

    /// The files read so far, without those left out.
    pub fn items(&self) -> &[Arc<ChannelMediaItem>] {
        &self.items
    }

    /// How many of the files read are left out.
    pub fn left_out(&self) -> usize {
        self.read_items.len() - self.items.len()
    }

    /// Leaves out the files of `people`, and of nobody else.
    pub fn leave_out(&mut self, people: Vec<UserId>) {
        self.without = people;
        self.sift();
    }

    fn sift(&mut self) {
        let shown = |i: &&Arc<ChannelMediaItem>| !self.without.contains(&i.user.id);
        self.items = self.read_items.iter().filter(shown).cloned().collect();
    }

    /// The months that hold files, newest first.
    pub fn months(&self) -> &[ChannelMediaMonth] {
        &self.months
    }

    /// Shows the other kind of files, from the start. Returns whether that
    /// is a change; the months have to be read again then.
    pub fn set_kind(&mut self, kind: MediaKind) -> bool {
        let changed = self.query.kind != kind;
        if changed {
            self.query.kind = kind;
            self.refilter();
        }
        changed
    }

    /// Keeps the files with `name` in their name; as [`Self::set_kind`].
    pub fn set_name(&mut self, name: &str) -> bool {
        let changed = self.query.name != name;
        if changed {
            name.clone_into(&mut self.query.name);
            self.refilter();
        }
        changed
    }

    /// Keeps the files `from` posted; as [`Self::set_kind`].
    pub fn set_from(&mut self, from: Option<UserId>) -> bool {
        let changed = self.query.from != from;
        if changed {
            self.query.from = from;
            self.refilter();
        }
        changed
    }

    /// Lists in `order`, from the month picked. Returns whether that is a
    /// change.
    pub fn set_order(&mut self, order: MediaOrder) -> bool {
        let changed = self.query.order != order;
        if changed {
            self.query.order = order;
            self.restart();
        }
        changed
    }

    /// Starts the list at `month`.
    pub fn jump(&mut self, month: &str) {
        self.query.month = Some(month.to_owned());
        self.restart();
    }

    fn refilter(&mut self) {
        self.query.month = None;
        self.restart();
    }

    fn restart(&mut self) {
        self.query.cursor = None;
        self.read_items.clear();
        self.items.clear();
        self.seen.clear();
        self.more = true;
        self.read = Read::Idle;
    }

    /// The months read for the filters as they stand; none when that failed.
    pub fn land_months(&mut self, months: Vec<ChannelMediaMonth>) {
        self.months = months;
    }

    /// Starts the next read, or the failed one again. `None` while one runs
    /// or when all are read.
    pub fn start(&mut self) -> Option<MediaQuery> {
        if self.read == Read::Running || !self.more {
            return None;
        }
        self.read = Read::Running;
        Some(self.query.clone())
    }

    /// Whether the next page can be read without the reader asking: a failed
    /// one waits for Retry.
    pub fn wants_more(&self) -> bool {
        self.more && self.read == Read::Idle
    }

    /// Takes the page the running read brought, `None` when it failed. The
    /// view drops a read whose filters changed.
    pub fn land(&mut self, page: Option<ChannelMediaPage>) {
        if self.read != Read::Running {
            return;
        }
        let Some(page) = page else {
            self.read = Read::Failed;
            return;
        };
        self.read = Read::Idle;
        // A cursor that stands still would ask for ever.
        self.more =
            !page.next_cursor.is_empty() && self.query.cursor.as_ref() != Some(&page.next_cursor);
        self.query.cursor = self.more.then_some(page.next_cursor);
        let new = page.items.into_iter();
        self.read_items.extend(
            new.filter(|i| self.seen.insert(i.attachment.id.clone()))
                .map(Arc::new),
        );
        self.sift();
    }

    /// Drops the items `gone` names: their message or their file was
    /// deleted. Returns whether one went.
    pub fn drop_gone(&mut self, gone: impl Fn(&ChannelMediaItem) -> bool) -> bool {
        let before = self.read_items.len();
        self.read_items.retain(|i| !gone(i));
        self.sift();
        self.read_items.len() != before
    }

    /// The rows, with a heading over each month in `tz` and `columns`
    /// pictures next to each other.
    pub fn rows(&self, tz: &TimeZone, columns: usize) -> Vec<MediaRow> {
        let across = match self.query.kind {
            MediaKind::Media => columns.max(1),
            MediaKind::Files => 1,
        };
        let mut rows = Vec::new();
        let mut month = None;
        for (ix, item) in self.items.iter().enumerate() {
            let key = month_of(&item.timestamp, tz);
            if month.as_ref() != Some(&key) {
                rows.push(MediaRow::Month(key.clone(), ix));
                month = Some(key);
            }
            match rows.last_mut() {
                Some(MediaRow::Items(from, to)) if *to - *from < across => *to = ix + 1,
                _ => rows.push(MediaRow::Items(ix, ix + 1)),
            }
        }
        rows
    }

    /// What goes under the files. Files left out are there all the same.
    pub fn foot(&self) -> MediaFoot {
        match self.read {
            Read::Failed => MediaFoot::Failed,
            Read::Running if self.items.is_empty() => MediaFoot::Loading,
            Read::Idle if self.read_items.is_empty() && !self.more => {
                if self.query.name.is_empty() && self.query.from.is_none() {
                    MediaFoot::Empty
                } else {
                    MediaFoot::NoMatch
                }
            }
            _ => MediaFoot::None,
        }
    }
}

/// `YYYY-MM` of a server time in `tz`, empty when it cannot be read.
fn month_of(time: &str, tz: &TimeZone) -> String {
    parse_server_time(time)
        .and_then(|unix| local_time(unix, tz))
        .map(|l| l.strftime("%Y-%m").to_string())
        .unwrap_or_default()
}

/// The month `YYYY-MM` in words: "October 2026", or "Oct" when `short`.
pub fn month_label(month: &str, short: bool) -> Option<String> {
    let first: Date = format!("{month}-01").parse().ok()?;
    let format = if short { "%b" } else { "%B %Y" };
    Some(first.strftime(format).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(items: &[(i64, &str, &str)], next: &str) -> ChannelMediaPage {
        let items: Vec<_> = (items.iter())
            .map(|(message, id, time)| {
                serde_json::json!({
                    "attachment": {"id": id, "filename": format!("{id}.png"), "size": 1},
                    "message_id": message, "user": {"id": 2, "username": "ann"},
                    "timestamp": time
                })
            })
            .collect();
        serde_json::from_value(serde_json::json!({"items": items, "next_cursor": next})).unwrap()
    }

    fn ids(p: &MediaPages) -> Vec<&str> {
        p.items().iter().map(|i| &*i.attachment.id).collect()
    }

    const OCT: &str = "2026-10-30 05:00:00";
    const SEP: &str = "2026-09-02 05:00:00";

    #[test]
    fn pages_follow_the_cursor_and_a_file_shows_once() {
        let mut p = MediaPages::new(&TimeZone::UTC);
        assert_eq!(p.start().unwrap().cursor, None);
        assert_eq!(p.start(), None, "one read at a time");
        assert_eq!(p.foot(), MediaFoot::Loading);
        p.land(Some(page(&[(9, "a", OCT), (9, "b", OCT)], "9_b")));
        assert!(p.wants_more());
        assert_eq!(p.start().unwrap().cursor.as_deref(), Some("9_b"));
        p.land(Some(page(&[(9, "b", OCT), (4, "c", SEP)], "")));
        assert_eq!(ids(&p), ["a", "b", "c"]);
        assert_eq!((p.start(), p.foot()), (None, MediaFoot::None));
    }

    #[test]
    fn a_failed_page_waits_and_is_asked_again() {
        let mut p = MediaPages::new(&TimeZone::UTC);
        p.start();
        p.land(Some(page(&[(9, "a", OCT)], "9_a")));
        p.start();
        p.land(None);
        assert_eq!(p.foot(), MediaFoot::Failed);
        assert!(!p.wants_more(), "not by itself");
        assert_eq!(p.start().unwrap().cursor.as_deref(), Some("9_a"));
        p.land(Some(page(&[(8, "b", OCT)], "9_a")));
        assert_eq!(ids(&p), ["a", "b"]);
        assert!(!p.wants_more(), "a cursor that stands still ends it");
    }

    #[test]
    fn a_filter_starts_over_and_the_order_keeps_the_month() {
        let mut p = MediaPages::new(&TimeZone::UTC);
        p.start();
        p.land(Some(page(&[(9, "a", OCT)], "")));
        p.jump("2026-09");
        let q = p.start().unwrap();
        assert_eq!((q.month.as_deref(), q.cursor), (Some("2026-09"), None));
        assert!(p.items().is_empty());
        assert!(p.set_order(MediaOrder::Oldest) && !p.set_order(MediaOrder::Oldest));
        assert_eq!(p.start().unwrap().month.as_deref(), Some("2026-09"));
        assert!(p.set_name("cat"));
        assert_eq!(p.start().unwrap().month, None);
        p.land(Some(page(&[], "")));
        assert_eq!(p.foot(), MediaFoot::NoMatch);
        assert!(p.set_name("") && !p.set_from(None));
        p.start();
        p.land(Some(page(&[], "")));
        assert_eq!(p.foot(), MediaFoot::Empty);
    }

    #[test]
    fn rows_break_at_a_month_and_after_the_last_column() {
        let mut p = MediaPages::new(&TimeZone::UTC);
        p.start();
        let all = ["a", "b", "c", "d"].map(|id| (9, id, OCT));
        let mut all = all.to_vec();
        all.push((4, "e", SEP));
        p.land(Some(page(&all, "")));
        let month = |m: &str, at| MediaRow::Month(m.into(), at);
        assert_eq!(
            p.rows(&TimeZone::UTC, 3),
            [
                month("2026-10", 0),
                MediaRow::Items(0, 3),
                MediaRow::Items(3, 4),
                month("2026-09", 4),
                MediaRow::Items(4, 5),
            ]
        );
        assert_eq!(p.rows(&TimeZone::UTC, 5)[1], MediaRow::Items(0, 4));
        assert!(p.drop_gone(|i| i.message_id.get() == 9));
        assert_eq!(
            p.rows(&TimeZone::UTC, 3),
            [month("2026-09", 0), MediaRow::Items(0, 1)]
        );
    }

    /// The files of people left out are counted, and come back in their
    /// place. A list of nothing else does not read as an empty channel.
    #[test]
    fn files_left_out_are_counted_and_come_back() {
        let mut p = MediaPages::new(&TimeZone::UTC);
        let (bob, eve) = (UserId::new(3).unwrap(), UserId::new(2).unwrap());
        p.leave_out(vec![eve]);
        p.start();
        let mut first = page(&[(9, "a", OCT), (8, "b", OCT), (7, "c", OCT)], "7_c");
        first.items[1].user.id = bob;
        p.land(Some(first));
        assert_eq!((ids(&p), p.left_out()), (vec!["b"], 2));
        assert_eq!(
            p.rows(&TimeZone::UTC, 3).last(),
            Some(&MediaRow::Items(0, 1))
        );
        p.leave_out(vec![bob, eve]);
        assert_eq!((ids(&p), p.left_out()), (vec![], 3));
        assert!(p.wants_more());
        p.start();
        assert_eq!(p.foot(), MediaFoot::Loading);
        p.land(Some(page(&[(6, "d", OCT)], "")));
        assert_eq!((p.foot(), p.left_out()), (MediaFoot::None, 4));
        assert!(p.drop_gone(|i| i.message_id.get() == 9));
        p.leave_out(Vec::new());
        assert_eq!((ids(&p), p.left_out()), (vec!["b", "c", "d"], 0));
    }

    #[test]
    fn a_month_is_that_of_the_viewers_clock() {
        let brussels = TimeZone::get("Europe/Brussels").unwrap();
        assert_eq!(month_of("2026-10-31 23:30:00", &brussels), "2026-11");
        assert_eq!(month_label("2026-11", false).unwrap(), "November 2026");
        assert_eq!(month_label("2026-11", true).unwrap(), "Nov");
        assert_eq!(month_label("", false), None);
    }
}
