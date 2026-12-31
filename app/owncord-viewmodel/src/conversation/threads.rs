//! The threads each session knows (UI-31): the whole set core sends as
//! `DeltaKind::ThreadsChanged`, kept per session for the starter chip and
//! the thread panel.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, MessageId, SessionId, ThreadRow};

use crate::parse_rfc3339;
use crate::revision::Revision;

/// The threads per session.
#[derive(Debug, Default, Clone)]
pub struct ThreadList {
    by_session: HashMap<SessionId, Known>,
}

/// What is known of one session.
#[derive(Debug, Default, Clone)]
struct Known {
    rows: Arc<[Arc<ThreadRow>]>,
    /// The open threads the viewer follows, per channel: the sidebar asks
    /// for them once per channel and draw.
    followed: Followed,
    /// Changes with which those are, their order and their names.
    followed_rev: Revision,
    /// Changes with which threads there are, their names and who may write
    /// in them.
    places: Revision,
    /// Changes with what the chip under a thread's first message shows: one
    /// for each thread, and one for all of a channel's under the channel.
    chips: HashMap<ChannelId, Revision>,
    /// Changes with each of them, the last.
    rev: Revision,
}

type Followed = HashMap<ChannelId, Vec<Arc<ThreadRow>>>;

impl ThreadList {
    /// No threads.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the set of `session` (the delta is the whole set).
    pub fn set(&mut self, session: SessionId, threads: Arc<[Arc<ThreadRow>]>) {
        let known = self.by_session.entry(session).or_default();
        known.note_shown(&threads);
        let followed = followed(&threads);
        if !same_rows(&known.followed, &followed) {
            known.followed_rev.bump();
        }
        known.followed = followed;
        known.rows = threads;
        known.rev.bump();
    }

    /// Changes with every change of `session`'s threads, after all the others.
    pub fn rev(&self, session: SessionId) -> Revision {
        self.of(session, |k| k.rev)
    }

    /// Changes with what the sidebar shows of `session`'s threads.
    pub(crate) fn followed_rev(&self, session: SessionId) -> Revision {
        self.of(session, |k| k.followed_rev)
    }

    /// Changes with which threads `session` has, their names and who may
    /// write in them.
    pub(crate) fn places_rev(&self, session: SessionId) -> Revision {
        self.of(session, |k| k.places)
    }

    /// Changes with the chip of thread `of`, or with that of any thread of
    /// the channel `of`.
    pub fn chip_rev(&self, session: SessionId, of: ChannelId) -> Revision {
        self.of(session, |k| k.chips.get(&of).copied().unwrap_or_default())
    }

    fn of(&self, session: SessionId, rev: impl FnOnce(&Known) -> Revision) -> Revision {
        self.by_session.get(&session).map(rev).unwrap_or_default()
    }

    /// Every thread known of `session`.
    pub fn all(&self, session: SessionId) -> &[Arc<ThreadRow>] {
        self.by_session.get(&session).map_or(&[], |k| &k.rows)
    }

    /// Thread `id` of `session`.
    pub fn get(&self, session: SessionId, id: ChannelId) -> Option<&Arc<ThreadRow>> {
        self.all(session).iter().find(|t| t.id == id)
    }

    /// The thread started on `message` of `session`.
    pub fn of_starter(&self, session: SessionId, message: MessageId) -> Option<&Arc<ThreadRow>> {
        (self.all(session).iter()).find(|t| t.starter == Some(message))
    }

    /// The open threads of `parent` the viewer follows, the one with the
    /// newest reply first.
    pub fn followed(&self, session: SessionId, parent: ChannelId) -> &[Arc<ThreadRow>] {
        (self.by_session.get(&session))
            .and_then(|k| k.followed.get(&parent))
            .map_or(&[], Vec::as_slice)
    }

    /// Forgets an ended session.
    pub fn session_ended(&mut self, session: SessionId) {
        self.by_session.remove(&session);
    }
}

impl Known {
    /// Counts what `rows` changes of what messages show of the threads.
    fn note_shown(&mut self, rows: &[Arc<ThreadRow>]) {
        let place = |t: &ThreadRow| (Arc::clone(&t.name), t.parent, t.owner, t.locked);
        let chip = |t: &ThreadRow| {
            let last = t.last_message_at.clone();
            (Arc::clone(&t.name), t.replies(), last, t.archived)
        };
        let mut chip_moved = |t: &ThreadRow| {
            for of in [t.id, t.parent] {
                self.chips.entry(of).or_default().bump();
            }
        };
        let mut before: HashMap<_, _> = self.rows.iter().map(|t| (t.id, t)).collect();
        let mut places = false;
        for t in rows {
            let old = before.remove(&t.id);
            if old.is_some_and(|old| Arc::ptr_eq(old, t)) {
                continue;
            }
            places |= old.map(|old| place(old)) != Some(place(t));
            if old.map(|old| chip(old)) != Some(chip(t)) {
                chip_moved(t);
            }
        }
        for gone in before.into_values() {
            places = true;
            chip_moved(gone);
        }
        if places {
            self.places.bump();
        }
    }
}

/// Whether the sidebar draws the same rows for both.
fn same_rows(a: &Followed, b: &Followed) -> bool {
    let shown = |t: &Arc<ThreadRow>| (t.id, Arc::clone(&t.name));
    a.len() == b.len()
        && a.iter().all(|(parent, a)| {
            (b.get(parent)).is_some_and(|b| a.iter().map(shown).eq(b.iter().map(shown)))
        })
}

/// The threads of `rows` that [`ThreadList::followed`] answers.
fn followed(rows: &[Arc<ThreadRow>]) -> Followed {
    let mut out = Followed::new();
    for t in rows {
        if !t.archived && t.following == Some(true) {
            out.entry(t.parent).or_default().push(Arc::clone(t));
        }
    }
    for threads in out.values_mut() {
        threads.sort_by_cached_key(|t| {
            let time = t.last_message_at.as_deref().unwrap_or(&t.created_at);
            let at = parse_rfc3339(time).unwrap_or_default();
            std::cmp::Reverse((at, t.id))
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::ThreadInfo;

    fn row(id: i64, starter: Option<i64>) -> Arc<ThreadRow> {
        let info: ThreadInfo = serde_json::from_value(serde_json::json!({
            "id": id, "parent_id": 1, "name": "t", "starter_message_id": starter,
            "archived": false, "locked": false, "auto_archive_minutes": 1440,
            "message_count": 0, "created_at": "2026-12-19T10:00:00Z"
        }))
        .unwrap();
        Arc::new(ThreadRow::from_wire(&info, None))
    }

    /// Thread `id` of channel `parent`, followed, with `change` made to it.
    fn followed_row(id: i64, parent: i64, change: impl FnOnce(&mut ThreadRow)) -> Arc<ThreadRow> {
        let mut t = ThreadRow::clone(&row(id, None));
        t.parent = ChannelId::new(parent).unwrap();
        t.following = Some(true);
        change(&mut t);
        Arc::new(t)
    }

    #[test]
    fn threads_are_found_per_session_and_end_with_it() {
        let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let mut l = ThreadList::new();
        l.set(s1, Arc::from(vec![row(50, Some(9)), row(51, None)]));
        let t = ChannelId::new(50).unwrap();
        assert!(l.get(s1, t).is_some());
        assert!(l.get(s2, t).is_none());
        assert_eq!(
            l.of_starter(s1, MessageId::new(9).unwrap()).map(|t| t.id),
            Some(t)
        );
        l.session_ended(s1);
        assert!(l.get(s1, t).is_none());
    }

    /// Only what changes about one of them says whether it is still followed,
    /// open, and the one with the newest reply.
    #[test]
    fn the_followed_ones_are_kept_per_channel_with_the_newest_reply_first() {
        let session = SessionId::new(1).unwrap();
        let mut l = ThreadList::new();
        let ids = |l: &ThreadList, parent| -> Vec<i64> {
            let threads = l.followed(session, ChannelId::new(parent).unwrap());
            threads.iter().map(|t| t.id.get()).collect()
        };
        let at = |at: &'static str| move |t: &mut ThreadRow| t.last_message_at = Some(at.into());
        let quiet = |id| followed_row(id, 1, |_| {});
        l.set(
            session,
            Arc::from([quiet(50), quiet(51), followed_row(52, 2, |_| {})]),
        );
        assert_eq!((ids(&l, 1), ids(&l, 2)), (vec![51, 50], vec![52]));

        let replied = followed_row(50, 1, at("2026-12-20T10:00:00Z"));
        l.set(session, Arc::from([replied, quiet(51)]));
        assert_eq!((ids(&l, 1), ids(&l, 2)), (vec![50, 51], vec![]));

        let left = followed_row(50, 1, |t| t.following = Some(false));
        let closed = followed_row(51, 1, |t| t.archived = true);
        l.set(session, Arc::from([left, closed]));
        assert_eq!(ids(&l, 1), Vec::<i64>::new());
        assert_eq!(l.all(session).len(), 2);
    }

    /// What a change of threads is to the sidebar, to the messages of any
    /// channel, and to those of channels 1 and 2.
    #[test]
    fn each_change_counts_for_what_shows_it() {
        let session = SessionId::new(1).unwrap();
        let mut l = ThreadList::new();
        let mut changes = |rows: &[Arc<ThreadRow>]| {
            let chip = |l: &ThreadList, of| l.chip_rev(session, ChannelId::new(of).unwrap());
            let revs = |l: &ThreadList| {
                let (sidebar, places) = (l.followed_rev(session), l.places_rev(session));
                [sidebar, places, chip(l, 1), chip(l, 2)]
            };
            let before = revs(&l);
            let last = l.rev(session);
            l.set(session, Arc::from(rows));
            let now = revs(&l);
            assert!(now.iter().all(|rev| *rev < l.rev(session)));
            let changed = std::array::from_fn(|i| now[i] != before[i]);
            assert_eq!(chip(&l, 50) > last, changed[2], "the one of channel 1");
            changed
        };
        let (one, two) = (|t: &mut ThreadRow| t.message_count = 1, |_: &mut _| {});
        let rows = [followed_row(50, 1, two), followed_row(60, 2, two)];
        assert_eq!(changes(&rows), [true; 4], "both are new");
        assert_eq!(changes(&rows), [false; 4]);

        let replied = [followed_row(50, 1, one), followed_row(60, 2, two)];
        assert_eq!(changes(&replied), [false, false, true, false], "a reply");

        let archived = followed_row(60, 2, |t| (t.archived, t.following) = (true, None));
        let rows = [Arc::clone(&replied[0]), archived];
        assert_eq!(changes(&rows), [true, false, false, true], "archived");
        let left = followed_row(60, 2, |t| t.following = None);
        let rows = [Arc::clone(&replied[0]), left];
        assert_eq!(changes(&rows), [false, false, false, true], "opened again");
        let rows = [Arc::clone(&replied[0]), followed_row(60, 2, two)];
        assert_eq!(changes(&rows), [true, false, false, false], "followed");

        let locked = followed_row(60, 2, |t| t.locked = true);
        let rows = [Arc::clone(&replied[0]), locked];
        assert_eq!(changes(&rows), [false, true, false, false], "a lock");

        let left = followed_row(60, 2, |t| (t.locked, t.following) = (true, None));
        let rows = [Arc::clone(&replied[0]), left];
        assert_eq!(changes(&rows), [true, false, false, false], "not followed");
        assert_eq!(changes(&rows[..1]), [false, true, false, true], "deleted");
    }
}
