//! One visit of a conversation (design UI-51): what was unread when it
//! opened, where the NEW line goes, and what arrived below the reader since.
//!
//! The line sits above the first loaded message newer than the read pointer
//! the conversation had when it opened, so it stays on its message while the
//! visit reads the channel, while older pages load, and moves to the next
//! message when its own is deleted. Without a pointer (nothing read yet, or a
//! direct message somebody just opened again) it is counted back from the
//! end instead. The counters are taken from the moment
//! the first rows are here: a conversation opened before the server's `ready`
//! only then knows what is unread.

use jiff::civil::DateTime;
use owncord_client::types::{HistoryEdge, MessageId, MessageKey, MessageRow, UnreadRow, UserId};

use crate::message_window::MessageWindow;

/// The server's cap on a channel's unread count: at it, the real number is
/// not known.
const UNREAD_CAP: u32 = 100;

/// Where a conversation opens once its rows are here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAt {
    /// At the NEW line, above this row.
    Line(MessageKey),
    /// Where the reader left it, or at the newest message: nothing unread.
    End,
    /// A jump to a message already placed it: nothing moves.
    Jump,
}

/// The unread bar over the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnreadBar {
    /// Messages unread when the visit began, capped as the server does.
    pub count: u32,
    /// When the first of them was sent; `None` when there are more than the
    /// server counts, whose first may not be loaded.
    pub since: Option<DateTime>,
}

/// The unread state of one visit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Visit {
    unread: u32,
    pointer: Option<MessageId>,
    placed: bool,
    /// A jump placed it in old history, away from what is unread.
    adrift: bool,
    dismissed: bool,
    line: Option<MessageId>,
    since: Option<DateTime>,
    attached: bool,
    at_end: bool,
    /// The newest message when the reader was last at the end.
    newest: Option<MessageId>,
    below: u32,
    /// A Mark Unread without its answer: the message, and what a refusal
    /// brings back.
    marked: Option<(MessageId, Opened)>,
    /// The messages from the marked one on are counted once all are here.
    count_marked: bool,
}

/// What decides the line and the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Opened {
    unread: u32,
    pointer: Option<MessageId>,
    dismissed: bool,
    count_marked: bool,
}

impl Visit {
    /// A visit that has not been placed yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The conversation's counters, taken until the visit is placed.
    pub fn counters(&mut self, row: UnreadRow) {
        if !self.placed {
            self.unread = row.unread;
            self.pointer = row.last_read;
        }
    }

    /// Follows the rows of `w`; `me` is the viewer. Answers once, when the
    /// rows are here, where the conversation opens.
    pub fn follow(&mut self, w: &MessageWindow, me: Option<UserId>) -> Option<OpenAt> {
        self.attached = w.newer() == HistoryEdge::End;
        if self.count_marked && self.attached {
            self.count_marked = false;
            self.unread = self.after_pointer(w, me);
        }
        self.find_line(w, me);
        self.count_below(w, me);
        if self.adrift && self.attached && !w.is_stale() {
            self.adrift = false;
            self.nothing_unread_left();
        }
        if self.placed {
            return None;
        }
        let loaded = !w.is_empty() || w.older() == HistoryEdge::End;
        let jumped = w
            .highlight()
            .is_some_and(|m| w.rows().iter().any(|r| r.row.server_id() == Some(m)));
        if jumped {
            self.placed = true;
            if self.attached && !w.is_stale() {
                self.nothing_unread_left();
            } else {
                // The line may be further on: it shows once the reader gets
                // to the newest messages.
                self.adrift = self.line.is_none();
            }
            return Some(OpenAt::Jump);
        }
        // A window painted from an earlier visit does not hold what arrived
        // since: with something unread, wait for the fresh rows.
        if !loaded || (self.unread > 0 && self.line.is_none() && w.is_stale()) {
            return None;
        }
        self.placed = true;
        match self.line {
            Some(id) => Some(OpenAt::Line(MessageKey::Server(id))),
            None => {
                self.nothing_unread_left();
                Some(OpenAt::End)
            }
        }
    }

    /// The newest rows are here. Without a line, what was unread is gone
    /// (deleted), and the next arrival is not the first unread message.
    fn nothing_unread_left(&mut self) {
        if self.line.is_none() {
            self.unread = 0;
        }
    }

    fn find_line(&mut self, w: &MessageWindow, me: Option<UserId>) {
        self.line = None;
        self.since = None;
        if self.unread == 0 {
            return;
        }
        if self.pointer.is_none() && (!self.placed || self.adrift) {
            // The rows of an earlier visit do not end with what is unread.
            if w.is_stale() || !self.attached {
                return;
            }
            self.pointer = self.before_unread(w, me);
        }
        let first = w.rows().iter().enumerate().find_map(|(ix, r)| {
            let id = r.row.server_id()?;
            (Some(id) > self.pointer).then_some((ix, id, r.local_time))
        });
        let Some((ix, id, time)) = first else {
            return;
        };
        // History the reader jumped to that lies wholly after the pointer
        // does not hold the first unread message.
        if ix == 0 && !self.attached && w.older() != HistoryEdge::End {
            return;
        }
        self.line = Some(id);
        self.since = time;
    }

    /// The message before the first of the unread ones, counted back from the
    /// end; `None` when that many are not loaded.
    fn before_unread(&self, w: &MessageWindow, me: Option<UserId>) -> Option<MessageId> {
        let unread = usize::try_from(self.unread).ok()?;
        let first = (w.rows().iter().rev())
            .filter(|r| Some(r.row.author) != me)
            .filter_map(|r| r.row.server_id())
            .nth(unread.checked_sub(1)?)?;
        (w.rows().iter().filter_map(|r| r.row.server_id()))
            .take_while(|id| *id < first)
            .last()
    }

    /// How many messages of others are newer than the pointer, up to what
    /// the server counts.
    fn after_pointer(&self, w: &MessageWindow, me: Option<UserId>) -> u32 {
        let n = (w.rows().iter().rev())
            .take_while(|r| r.row.server_id().is_none_or(|id| Some(id) > self.pointer))
            .filter(|r| r.row.server_id().is_some() && Some(r.row.author) != me)
            .count();
        u32::try_from(n).unwrap_or(UNREAD_CAP).min(UNREAD_CAP)
    }

    /// The viewer marks `message` unread: the line goes above it and the bar
    /// counts from there. Call [`Self::follow`] after it.
    pub fn mark_unread(&mut self, message: MessageId) {
        if !self.placed {
            return;
        }
        let before = Opened {
            unread: self.unread,
            pointer: self.pointer,
            dismissed: self.dismissed,
            count_marked: self.count_marked,
        };
        self.marked = Some((message, before));
        self.pointer = MessageId::new(message.get() - 1);
        self.dismissed = false;
        self.count_marked = true;
    }

    /// The answer to [`Self::mark_unread`] of `message`. Refused, the line
    /// and the bar go back to what they were. Call [`Self::follow`] after it.
    pub fn marked_unread(&mut self, message: MessageId, done: bool) {
        if let Some((_, before)) = self.marked.take_if(|(m, _)| *m == message)
            && !done
        {
            self.unread = before.unread;
            self.pointer = before.pointer;
            self.dismissed = before.dismissed;
            self.count_marked = before.count_marked;
        }
    }

    fn count_below(&mut self, w: &MessageWindow, me: Option<UserId>) {
        let latest = w.rows().iter().rev().find_map(|r| r.row.server_id());
        // Rows of a window deep in history are not arrivals.
        if !self.attached {
            self.newest = None;
            self.below = 0;
            return;
        }
        if self.at_end || self.newest.is_none() {
            self.newest = latest;
        }
        let newest = self.newest;
        let below = w
            .rows()
            .iter()
            .rev()
            .take_while(|r| r.row.server_id().is_none_or(|id| Some(id) > newest))
            .filter(|r| r.row.server_id().is_some() && Some(r.row.author) != me)
            .count();
        self.below = u32::try_from(below).unwrap_or(u32::MAX);
    }

    /// The reader reached the newest message, or left it. Reaching it ends
    /// the unread bar. Call [`Self::follow`] after it.
    pub fn set_at_end(&mut self, at_end: bool) {
        self.at_end = at_end;
        if at_end && self.placed && self.attached {
            self.dismissed = true;
        }
    }

    /// Hides the unread bar for the rest of the visit.
    pub fn dismiss(&mut self) {
        self.dismissed = true;
    }

    /// Whether it is decided where the conversation opened. Nothing counts
    /// as read before that.
    #[must_use]
    pub fn placed(&self) -> bool {
        self.placed
    }

    /// The message the NEW line sits above.
    #[must_use]
    pub fn line(&self) -> Option<MessageId> {
        self.line
    }

    /// Whether the window reaches the newest message.
    #[must_use]
    pub fn attached(&self) -> bool {
        self.attached
    }

    /// Messages of others that arrived below the reader.
    #[must_use]
    pub fn below(&self) -> u32 {
        self.below
    }

    /// Whether one of the messages [`Self::below`] counts is `wanted`.
    pub fn any_below(
        &self,
        w: &MessageWindow,
        me: Option<UserId>,
        wanted: impl Fn(&MessageRow) -> bool,
    ) -> bool {
        self.below > 0
            && (w.rows().iter().rev())
                .take_while(|r| r.row.server_id().is_none_or(|id| Some(id) > self.newest))
                .any(|r| Some(r.row.author) != me && wanted(&r.row))
    }

    /// The unread bar, while the visit has unread messages the reader has
    /// not reached the end of.
    #[must_use]
    pub fn bar(&self) -> Option<UnreadBar> {
        if self.dismissed || !self.placed || self.unread == 0 || !self.attached {
            return None;
        }
        self.line?;
        Some(UnreadBar {
            count: self.unread,
            since: self.since.filter(|_| self.unread < UNREAD_CAP),
        })
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use owncord_client::types::{Delta, DeltaKind, JumpLanding, Rev, SessionId, WindowKey};

    use super::*;
    use crate::fixtures;

    fn window(rows: usize, older: HistoryEdge, newer: HistoryEdge, stale: bool) -> MessageWindow {
        let key = WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
        let mut w = MessageWindow::new(key, TimeZone::UTC);
        put(&mut w, rows, older, newer, stale);
        w
    }

    fn put(
        w: &mut MessageWindow,
        rows: usize,
        older: HistoryEdge,
        newer: HistoryEdge,
        stale: bool,
    ) {
        let window = w.key();
        let kinds = [
            DeltaKind::WindowSnapshot {
                window,
                rev: Rev(1),
                rows: fixtures::messages(fixtures::GENERAL, rows),
                stale,
            },
            DeltaKind::HistoryChanged {
                window,
                older,
                newer,
            },
        ];
        for kind in kinds {
            w.apply(&Delta {
                session_id: SessionId::new(1).unwrap(),
                rev: Rev(1),
                kind,
            });
        }
    }

    fn id(w: &MessageWindow, ix: usize) -> MessageId {
        w.rows()[ix].row.server_id().unwrap()
    }

    fn unread(count: u32, last_read: Option<MessageId>) -> UnreadRow {
        let mut r = UnreadRow::default();
        r.unread = count;
        r.last_read = last_read;
        r
    }

    const END: HistoryEdge = HistoryEdge::End;
    const MORE: HistoryEdge = HistoryEdge::More;

    #[test]
    fn a_visit_opens_at_the_first_unread_message_and_the_line_stays() {
        let w = window(6, END, END, false);
        let mut v = Visit::new();
        v.counters(unread(2, Some(id(&w, 3))));
        assert_eq!(v.bar(), None, "not placed yet");
        let line = id(&w, 4);
        assert_eq!(
            v.follow(&w, None),
            Some(OpenAt::Line(MessageKey::Server(line)))
        );
        let bar = v.bar().unwrap();
        assert_eq!((bar.count, bar.since), (2, w.rows()[4].local_time));
        // Reading the channel moves the pointer; the visit keeps its own.
        v.counters(unread(0, Some(id(&w, 5))));
        v.set_at_end(true);
        assert_eq!(v.follow(&w, None), None, "answered once");
        assert_eq!((v.line(), v.bar()), (Some(line), None));
    }

    /// Without a read pointer (a direct message opened again) the line goes
    /// above the last unread messages, not above everything loaded, and it
    /// stays there while older pages load.
    #[test]
    fn without_a_pointer_the_line_is_counted_from_the_end() {
        let mut w = window(6, MORE, END, false);
        let mut v = Visit::new();
        v.counters(unread(1, None));
        let line = id(&w, 5);
        let at = OpenAt::Line(MessageKey::Server(line));
        assert_eq!(v.follow(&w, None), Some(at));
        put(&mut w, 9, END, END, false);
        assert_eq!(v.follow(&w, None), None);
        assert_eq!(v.line(), Some(line));

        // More unread than loaded: above everything.
        let w = window(4, MORE, END, false);
        let mut v = Visit::new();
        v.counters(unread(30, None));
        let at = OpenAt::Line(MessageKey::Server(id(&w, 0)));
        assert_eq!(v.follow(&w, None), Some(at));
    }

    /// A window painted from an earlier visit holds nothing unread yet: the
    /// visit waits for the fresh rows instead of opening at the end.
    #[test]
    fn a_stale_window_waits_for_its_fresh_rows() {
        let mut w = window(4, END, END, true);
        let mut v = Visit::new();
        v.counters(unread(2, Some(id(&w, 3))));
        assert_eq!(v.follow(&w, None), None);
        assert!(!v.placed());
        put(&mut w, 6, END, END, false);
        let line = MessageKey::Server(id(&w, 4));
        assert_eq!(v.follow(&w, None), Some(OpenAt::Line(line)));
    }

    #[test]
    fn nothing_unread_opens_at_the_end_and_later_arrivals_get_no_line() {
        let mut w = window(4, END, END, true);
        let mut v = Visit::new();
        v.counters(unread(0, Some(id(&w, 3))));
        assert_eq!(v.follow(&w, None), Some(OpenAt::End));
        put(&mut w, 6, END, END, false);
        assert_eq!((v.follow(&w, None), v.line()), (None, None));
        // Unread, but deleted since.
        let mut v = Visit::new();
        v.counters(unread(1, Some(id(&w, 5))));
        assert_eq!(v.follow(&w, None), Some(OpenAt::End));
        put(&mut w, 8, END, END, false);
        v.follow(&w, None);
        assert_eq!((v.line(), v.bar()), (None, None));
        // An empty conversation is placed too.
        let mut v = Visit::new();
        assert_eq!(v.follow(&window(0, MORE, END, false), None), None);
        let empty = window(0, END, END, false);
        assert_eq!(v.follow(&empty, None), Some(OpenAt::End));
    }

    /// A jump into a conversation with something unread wins over the NEW
    /// line, which stays where it belongs.
    #[test]
    fn a_jump_places_the_conversation_and_keeps_the_line() {
        let mut w = window(6, END, END, false);
        let target = id(&w, 1);
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(2),
            kind: DeltaKind::JumpTarget {
                window: w.key(),
                message: target,
                landing: JumpLanding::Found,
            },
        });
        let mut v = Visit::new();
        v.counters(unread(2, Some(id(&w, 3))));
        assert_eq!(v.follow(&w, None), Some(OpenAt::Jump));
        assert_eq!(v.line(), Some(id(&w, 4)));
        assert_eq!(v.follow(&w, None), None);
    }

    /// A jump far above what is unread: the line and the bar come with the
    /// newest messages. Edge case: without a read pointer the line is counted
    /// back from the end, which old history does not hold.
    #[test]
    fn the_line_shows_when_the_reader_comes_back_from_a_jump() {
        for known in [true, false] {
            let mut w = window(3, MORE, MORE, false);
            w.apply(&Delta {
                session_id: SessionId::new(1).unwrap(),
                rev: Rev(2),
                kind: DeltaKind::JumpTarget {
                    window: w.key(),
                    message: id(&w, 1),
                    landing: JumpLanding::Found,
                },
            });
            let all = window(8, MORE, END, false);
            let mut v = Visit::new();
            v.counters(unread(3, known.then(|| id(&all, 4))));
            assert_eq!(v.follow(&w, None), Some(OpenAt::Jump));
            v.set_at_end(true);
            assert_eq!((v.line(), v.bar()), (None, None));
            v.set_at_end(false);

            put(&mut w, 8, MORE, END, false);
            assert_eq!(v.follow(&w, None), None);
            assert_eq!(v.line(), Some(id(&w, 5)), "pointer known: {known}");
            assert_eq!(v.bar().map(|b| b.count), Some(3));
        }
    }

    /// Mark Unread moves the line and the bar at once. Edge case: a refusal
    /// brings the earlier ones back, an answer to an older one does nothing.
    #[test]
    fn mark_unread_moves_the_line_until_it_is_refused() {
        let w = window(8, MORE, END, false);
        let mut v = Visit::new();
        v.counters(unread(1, Some(id(&w, 6))));
        v.follow(&w, None);
        v.set_at_end(true);
        assert_eq!((v.line(), v.bar()), (Some(id(&w, 7)), None));

        let mark = |v: &mut Visit, ix| {
            v.mark_unread(id(&w, ix));
            assert_eq!(v.follow(&w, None), None);
        };
        mark(&mut v, 2);
        assert_eq!(v.line(), Some(id(&w, 2)));
        assert_eq!(v.bar().map(|b| b.count), Some(6));
        v.marked_unread(id(&w, 5), false);
        v.follow(&w, None);
        assert_eq!(v.line(), Some(id(&w, 2)));
        v.marked_unread(id(&w, 2), false);
        v.follow(&w, None);
        assert_eq!((v.line(), v.bar()), (Some(id(&w, 7)), None));

        mark(&mut v, 4);
        v.marked_unread(id(&w, 4), true);
        v.marked_unread(id(&w, 4), false);
        v.follow(&w, None);
        assert_eq!(v.line(), Some(id(&w, 4)));
        assert_eq!(v.bar().map(|b| b.count), Some(4));
    }

    /// In old history the count waits for the newest messages.
    #[test]
    fn a_message_marked_in_old_history_is_counted_when_all_are_here() {
        let mut w = window(3, MORE, END, false);
        let mut v = Visit::new();
        v.follow(&w, None);
        put(&mut w, 3, MORE, MORE, false);
        v.mark_unread(id(&w, 1));
        v.follow(&w, None);
        assert_eq!(v.bar(), None);
        put(&mut w, 8, MORE, END, false);
        v.follow(&w, None);
        assert_eq!(v.line(), Some(id(&w, 1)));
        assert_eq!(v.bar().map(|b| b.count), Some(7));
    }

    #[test]
    fn at_the_servers_cap_the_bar_names_no_time() {
        let w = window(6, MORE, END, false);
        let mut v = Visit::new();
        v.counters(unread(100, None));
        v.follow(&w, None);
        assert_eq!(
            v.bar(),
            Some(UnreadBar {
                count: 100,
                since: None
            })
        );
    }

    #[test]
    fn arrivals_below_the_reader_are_counted_without_the_viewers_own() {
        let mut w = window(4, END, END, false);
        let mut v = Visit::new();
        v.follow(&w, None);
        v.set_at_end(true);
        v.follow(&w, None);
        v.set_at_end(false);
        put(&mut w, 9, END, END, false);
        let me = w.rows()[6].row.author;
        let mine = w.rows()[4..].iter().filter(|r| r.row.author == me).count();
        v.follow(&w, Some(me));
        assert_eq!(v.below() as usize, 5 - mine);
        // Deep in history nothing counts as new, and no bar shows.
        put(&mut w, 9, END, MORE, false);
        v.follow(&w, Some(me));
        assert_eq!((v.below(), v.attached()), (0, false));
        put(&mut w, 9, END, END, false);
        v.set_at_end(true);
        v.follow(&w, Some(me));
        assert_eq!(v.below(), 0);
    }
}
