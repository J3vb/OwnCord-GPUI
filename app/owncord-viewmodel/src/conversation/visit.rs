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

use crate::conversation::window::MessageWindow;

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

    /// How many messages were unread when the visit began, or from the one
    /// marked unread on; capped as the server does.
    #[must_use]
    pub fn opened_unread(&self) -> u32 {
        self.unread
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
mod tests;
