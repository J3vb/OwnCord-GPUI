//! Unread counters and read marking (protocol.md "Channel Focus and Read
//! State"; architecture 4.7, D-31).
//!
//! `ready` gives each text, announcement and voice channel its counters.
//! Afterwards they move by `read_state` (replaces outright), `mention_count`
//! (a total), `channel_activity` (one more unread message in a channel this
//! connection is not subscribed to) and live `chat_message`s. A message
//! written just before its channel is opened comes with neither: the read of
//! the channel says that it is there ([`ReadTracker::found`]).
//!
//! The channel being **read** is the main pane's channel while the window is
//! focused and scrolled to the bottom (derived from `VisiblePanes` only).
//! Once its window shows live rows, it is read up to the newest row shown:
//! the badge clears and a `mark_read` with that message id is queued, so a
//! mark never covers a message the window has not shown. Marks go out at
//! most once a [`MARK_INTERVAL`], at most [`MARK_BATCH`] at a time (the
//! server drops frames over 5 per second); one that could not be written is
//! queued again.
//!
//! A channel the reader marked unread ([`ReadTracker::hold`]) is **held**:
//! nothing it shows counts as read, or the next frame would undo the mark.
//! The hold ends when the reader leaves the channel or its server, marks it
//! as read, sends in it, or sees a new message arrive after having been away
//! from it (scrolled up, or the window in the background).
//!
//! The threads the viewer **follows** have counters too: `ready.threads`
//! seeds them, the same frames move them, and unfollowing drops them. A
//! mention makes its reader follow the thread, and the server may tell the
//! follow last: what came before it is kept, and starts the counters.
//!
//! `mention_count` carries the server's total, which also knows whether an
//! `@here` reached this reader. It is ignored for the channel being read,
//! whose marks reset it. A resume does not replay it, so a replayed message
//! that mentions the viewer is counted here; the next total replaces that.
//!
//! A reader who scrolls through unread messages without reaching the end
//! reads as far as the newest one seen ([`ReadTracker::seen`]).

mod threads;

use crate::delta::DeltaKind;
use crate::rows::UNREAD_CAP;
use crate::rows::UnreadRow;
use owncord_proto::payloads::{ActivityEntry, ChatMessage, ReadState, ReadyChannel};
use owncord_proto::{ChannelId, MessageId, UserId};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;
use tokio::time::Instant;

mod deletes;
mod found;
mod marks;
mod panes;

use threads::one_more;

pub use panes::ReadPanes;

/// The least time between two batches of `mark_read` frames: more than the
/// second the server counts over, so that no two batches share one.
pub const MARK_INTERVAL: Duration = Duration::from_millis(1100);

/// The most `mark_read` frames sent at once.
pub const MARK_BATCH: usize = 4;

/// The most `mark_read` frames the server takes in one second, from all of
/// the user's devices together. It drops the rest without a word.
const MARK_BURST: usize = 5;

/// How long a written mark waits for its `read_state` before it is written
/// once more.
const MARK_ANSWER: Duration = Duration::from_secs(5);

/// The most ids without counters whose news is kept.
const MAX_AHEAD_OF_FOLLOW: usize = 256;

/// A mark written to the server.
#[derive(Debug, Clone, Copy)]
struct SentMark {
    id: MessageId,
    at: Instant,
    /// Written twice: it is not queued a third time.
    repeat: bool,
}

/// The counters of one session.
#[derive(Debug, Default)]
pub struct ReadTracker {
    rows: BTreeMap<ChannelId, UnreadRow>,
    /// The rows that are followed threads: `ready.channels` says nothing
    /// about them.
    threads: BTreeSet<ChannelId>,
    panes: ReadPanes,
    /// Conversations whose window may miss messages: nothing that comes for
    /// them counts as read, also while they are on screen.
    behind: BTreeSet<ChannelId>,
    queued: BTreeMap<ChannelId, MessageId>,
    /// Marks written that no `read_state` has confirmed yet.
    sent: BTreeMap<ChannelId, SentMark>,
    /// Queued marks that were written once already and got no answer.
    repeats: BTreeSet<ChannelId>,
    /// Each channel's pointer as the server last said it.
    confirmed: BTreeMap<ChannelId, MessageId>,
    /// The furthest each pointer was, also when it moved back since: a
    /// message up to there that comes later says nothing new.
    furthest: BTreeMap<ChannelId, MessageId>,
    /// Channels marked unread and not read since; whether the reader has
    /// been away from them meanwhile.
    held: BTreeMap<ChannelId, bool>,
    /// Marks a hold took out of the queue, for when it comes to nothing.
    withdrawn: BTreeMap<ChannelId, MessageId>,
    /// The newest message a channel's counter heard of, once it is known to
    /// be deleted: no row shown can reach it.
    gone: BTreeMap<ChannelId, MessageId>,
    /// Mentions counted here, until the server next says the total.
    counted: BTreeMap<ChannelId, BTreeSet<MessageId>>,
    /// The messages counted as unread last, a few of each channel.
    arrived: BTreeMap<ChannelId, VecDeque<MessageId>>,
    /// Messages of each channel that only a read showed so far, all newer
    /// than what its row knows, and whether that row may count them
    /// ([`found`]).
    found: BTreeMap<ChannelId, BTreeMap<MessageId, found::Counted>>,
    /// Mentions the server's total counted for a channel not live, before
    /// the message itself was heard of.
    ahead: BTreeMap<ChannelId, u32>,
    /// What came for ids without counters: threads not followed (yet).
    before_follow: BTreeMap<ChannelId, UnreadRow>,
    last_mark: Option<Instant>,
}

fn delta(channel: ChannelId, row: UnreadRow) -> DeltaKind {
    DeltaKind::UnreadChanged {
        channel,
        unread: row,
    }
}

fn capped(row: UnreadRow) -> UnreadRow {
    UnreadRow {
        unread: row.unread.min(UNREAD_CAP),
        ..row
    }
}

/// `row` with everything up to `id`, its newest message, read.
fn read_up_to(row: UnreadRow, id: MessageId) -> UnreadRow {
    UnreadRow {
        unread: 0,
        mentions: 0,
        last_read: newer(row.last_read, Some(id)),
        ..row
    }
}

fn newer(a: Option<MessageId>, b: Option<MessageId>) -> Option<MessageId> {
    a.max(b)
}

impl ReadTracker {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// A channel's counters, if it has any.
    pub fn get(&self, channel: ChannelId) -> Option<UnreadRow> {
        let row = self.rows.get(&channel).copied()?;
        Some(self.with_found(channel, row))
    }

    /// Sets a row and returns its delta when it changed. What it knows of or
    /// reads is not [`Self::found`] any more.
    fn set(&mut self, channel: ChannelId, row: UnreadRow) -> Option<DeltaKind> {
        let old = self.get(channel);
        self.rows.insert(channel, row);
        if let Some(found) = self.found.get_mut(&channel) {
            let known = row.last_message.max(row.last_read);
            found.retain(|id, _| Some(*id) > known);
        }
        let row = self.with_found(channel, row);
        (old != Some(row)).then(|| delta(channel, row))
    }

    /// The newest message the counter of `channel` heard of.
    pub fn last_message(&self, channel: ChannelId) -> Option<MessageId> {
        self.get(channel).and_then(|r| r.last_message)
    }

    /// Every counter, as a change.
    pub fn everything(&self) -> impl Iterator<Item = DeltaKind> {
        let shown = |(c, row): (&ChannelId, &UnreadRow)| delta(*c, self.with_found(*c, *row));
        self.rows.iter().map(shown)
    }

    /// `ready`: the server's counters for every channel that has them. A
    /// channel without them (forum, older server) has no row.
    pub fn ready(&mut self, channels: &[ReadyChannel]) -> Vec<DeltaKind> {
        self.ready_with(channels, &[])
    }

    /// [`Self::ready`] plus the counters of the open DMs, which the guild
    /// channel list does not carry.
    pub fn ready_with(
        &mut self,
        channels: &[ReadyChannel],
        dms: &[(ChannelId, UnreadRow)],
    ) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for c in self.found.keys().copied().collect::<Vec<_>>() {
            self.settle_found(c, None);
        }
        let mut keep = self.threads.clone();
        for (c, row) in dms {
            keep.insert(*c);
            self.told(*c, row.last_read);
            let row = self.less_queued(*c, capped(*row));
            out.extend(self.set(*c, row));
        }
        for c in channels {
            let Some(unread) = c.unread_count else {
                continue;
            };
            keep.insert(c.id);
            self.told(c.id, c.last_read_message_id);
            let row = UnreadRow {
                unread: unread.min(UNREAD_CAP),
                mentions: c.mention_count.unwrap_or(0),
                last_read: c.last_read_message_id,
                last_message: c.last_message_id,
            };
            let row = self.less_queued(c.id, row);
            out.extend(self.set(c.id, row));
        }
        // A channel gone from the tree is dropped by its `ChannelRemoved`;
        // one still there without counters (a warm-start row the server no
        // longer counts) is shown as read.
        for c in self.rows.keys().filter(|c| !keep.contains(c)) {
            out.push(delta(*c, UnreadRow::default()));
        }
        self.rows.retain(|c, _| keep.contains(c));
        self.queued.retain(|c, _| keep.contains(c));
        self.repeats.retain(|c| keep.contains(c));
        self.sent.retain(|c, _| keep.contains(c));
        self.confirmed = channels
            .iter()
            .filter_map(|c| Some((c.id, c.last_read_message_id?)))
            .collect();
        self.furthest.retain(|c, _| keep.contains(c));
        self.held.retain(|c, _| keep.contains(c));
        self.counted.clear();
        self.arrived.clear();
        self.ahead.clear();
        self.before_follow.clear();
        out
    }

    /// Seeds or replaces one conversation's counters (a DM that opened, or
    /// a fresh DM list).
    pub fn seed(&mut self, channel: ChannelId, row: UnreadRow) -> Option<DeltaKind> {
        self.told(channel, row.last_read);
        self.settle_found(channel, None);
        self.set(channel, capped(row))
    }

    /// Whether the window of `channel` may miss messages, as it is now:
    /// [`Self::sync`] does not read it then.
    pub fn set_behind(&mut self, channel: ChannelId, behind: bool) {
        if behind {
            self.behind.insert(channel);
        } else {
            self.behind.remove(&channel);
        }
    }

    /// Whether what comes for `channel` is read at once.
    fn reads(&self, channel: ChannelId) -> bool {
        self.is_reading(channel) && !self.behind.contains(&channel)
    }

    /// A live `chat_message` (the window may or may not be on screen). A
    /// message at or below the newest one known was counted already. The
    /// channel being read counts nothing: [`Self::sync`] reads it.
    /// `mention` counts it as a mention too (a replay, see the module).
    pub fn message(
        &mut self,
        m: &ChatMessage,
        me: Option<UserId>,
        mention: bool,
    ) -> Option<DeltaKind> {
        let c = m.channel_id;
        let mine = me == Some(m.user.id);
        self.settle_found(c, Some(m.id));
        let Some(row) = self.rows.get(&c).copied() else {
            self.note_before_follow(c, |row| {
                if one_more(row, m.id) && mine {
                    *row = read_up_to(*row, m.id);
                }
            });
            return None;
        };
        if row.last_message >= Some(m.id) {
            return if mine {
                self.wrote_before(row, m)
            } else {
                None
            };
        }
        if mine {
            return self.wrote(c, m.id);
        }
        if self.held.get(&c) == Some(&true) && self.panes.is_reading(c) {
            self.held.remove(&c);
        }
        let mut next = UnreadRow {
            last_message: Some(m.id),
            ..row
        };
        if !self.reads(c) {
            next.unread = self.with_one_more(c, row, m.id);
            self.note_arrived(c, m.id);
            if mention && !self.mention_told(c, m.id) {
                match self.ahead.get_mut(&c) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => next.mentions = next.mentions.saturating_add(1),
                }
                self.counted.entry(c).or_default().insert(m.id);
            }
        }
        self.set(c, next)
    }

    /// The viewer wrote `id` in `channel`, and the server reads a channel for
    /// who writes in it. Told by the message, or by the answer to it when
    /// the channel is not live.
    pub fn wrote(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let row = self.rows.get(&channel).copied()?;
        if row.last_message >= Some(id) {
            return None;
        }
        self.held.remove(&channel);
        self.ahead.remove(&channel);
        // The counters start again here: newer ones are not among them.
        self.found_may_count(channel, false, false);
        let last_message = Some(id);
        let row = UnreadRow {
            last_message,
            ..row
        };
        self.set(channel, read_up_to(row, id))
    }

    /// `read_state`: replaces pointer and counters; the channel being read
    /// keeps no badge.
    pub fn read_state(&mut self, r: &ReadState) -> Vec<DeltaKind> {
        let c = r.channel_id;
        // Counters with something unread may count what was found. Without
        // anything they are from before that.
        self.found_may_count(c, r.unread_count > 0, r.mention_count > 0);
        let Some(row) = self.rows.get(&c).copied() else {
            if let Some(row) = self.before_follow.get_mut(&c) {
                *row = UnreadRow {
                    unread: r.unread_count,
                    mentions: r.mention_count,
                    last_read: r.last_read(),
                    last_message: newer(row.last_message, r.last_read()),
                };
            }
            return Vec::new();
        };
        self.counted.remove(&c);
        self.ahead.remove(&c);
        let last_read = r.last_read();
        // A pointer moved back was marked unread on another device: an
        // unconfirmed mark from before must not be sent again over it.
        let back = last_read < self.confirmed.get(&c).copied();
        if back
            || self
                .sent
                .get(&c)
                .is_some_and(|mark| last_read >= Some(mark.id))
        {
            self.sent.remove(&c);
        }
        match last_read {
            Some(id) => self.confirmed.insert(c, id),
            None => self.confirmed.remove(&c),
        };
        self.told(c, last_read);
        let reading = self.reads(c);
        let next = UnreadRow {
            unread: if reading {
                0
            } else {
                r.unread_count.min(UNREAD_CAP)
            },
            mentions: if reading { 0 } else { r.mention_count },
            last_read,
            last_message: newer(row.last_message, last_read),
        };
        self.set(c, next).into_iter().collect()
    }

    /// `mention_count`: the server's total, ignored for the channel being
    /// read (its marks reset the total).
    pub fn mention_count(&mut self, channel: ChannelId, count: u32) -> Vec<DeltaKind> {
        let Some(row) = self.rows.get(&channel).copied() else {
            self.note_before_follow(channel, |row| row.mentions = count);
            return Vec::new();
        };
        if self.reads(channel) {
            return Vec::new();
        }
        self.counted.remove(&channel);
        let rise = count.saturating_sub(row.mentions);
        if rise > 0 {
            self.found_may_mention(channel);
        }
        if rise > 0 && !self.panes.is_live(channel) {
            let ahead = self.ahead.entry(channel).or_default();
            *ahead = ahead.saturating_add(rise);
        } else if count < row.mentions {
            self.ahead.remove(&channel);
        }
        let mut next = UnreadRow {
            mentions: count,
            ..row
        };
        // The message came before its thread was followed, and the total
        // after it: nothing else says that it is unread.
        if self.with_found(channel, row).unread == 0 && row.last_message > row.last_read {
            next.unread = count.min(UNREAD_CAP);
        }
        self.set(channel, next).into_iter().collect()
    }

    /// `channel_activity`: one more unread message per entry newer than
    /// what the channel knows. One that is live as well was not yet when the
    /// message was written: no `chat_message` told of it. The channel being
    /// read counts nothing: [`Self::sync`] reads it.
    pub fn activity(&mut self, entries: &[ActivityEntry]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for e in entries {
            let c = e.channel_id;
            self.settle_found(c, Some(e.message_id));
            if self.reads(c) {
                continue;
            }
            let Some(row) = self.rows.get(&c).copied() else {
                self.note_before_follow(c, |row| {
                    one_more(row, e.message_id);
                });
                continue;
            };
            if row.last_message >= Some(e.message_id) {
                continue;
            }
            self.ahead.remove(&c);
            let next = UnreadRow {
                unread: self.with_one_more(c, row, e.message_id),
                last_message: Some(e.message_id),
                ..row
            };
            out.extend(self.set(c, next));
        }
        out
    }

    /// The channel was removed; its `ChannelRemoved` tells the views.
    pub fn channel_gone(&mut self, channel: ChannelId) {
        self.rows.remove(&channel);
        self.found.remove(&channel);
        self.behind.remove(&channel);
        self.furthest.remove(&channel);
        self.gone.remove(&channel);
        self.counted.remove(&channel);
        self.found.remove(&channel);
        self.ahead.remove(&channel);
        self.queued.remove(&channel);
        self.repeats.remove(&channel);
        self.sent.remove(&channel);
        self.held.remove(&channel);
        self.withdrawn.remove(&channel);
    }
}

#[cfg(test)]
mod tests;
