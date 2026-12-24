//! Unread counters and read marking (protocol.md "Channel Focus and Read
//! State"; architecture 4.7, D-31).
//!
//! `ready` gives each text, announcement and voice channel its counters.
//! Afterwards they move by `read_state` (replaces outright), `mention_count`
//! (a total), `channel_activity` (one more unread message in a channel this
//! connection is not subscribed to) and live `chat_message`s.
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

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use owncord_proto::payloads::{ActivityEntry, ChatMessage, ReadState, ReadyChannel};
use owncord_proto::{ChannelId, MessageId, UserId};
use tokio::time::Instant;

use crate::delta::DeltaKind;
use crate::rows::UnreadRow;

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

/// The server's cap on `unread_count`; the client shows it as "99+".
pub const UNREAD_CAP: u32 = 100;

/// The most ids without counters whose news is kept.
const MAX_AHEAD_OF_FOLLOW: usize = 256;

/// Which panes are on screen, as far as read state cares.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadPanes {
    /// The conversations being read, while the window is focused: the main
    /// pane's channel, the DM popup's and the open thread, each when it is
    /// at the bottom.
    pub reading: [Option<ChannelId>; 3],
    /// Channels with a live subscription (main, thread, DM popup): their own
    /// `chat_message`s count, so `channel_activity` for them is ignored.
    pub live: [Option<ChannelId>; 3],
}

impl ReadPanes {
    fn is_reading(&self, c: ChannelId) -> bool {
        self.reading.contains(&Some(c))
    }

    fn is_live(&self, c: ChannelId) -> bool {
        self.live.contains(&Some(c))
    }
}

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
        self.rows.get(&channel).copied()
    }

    /// Sets a row and returns its delta when it changed.
    fn set(&mut self, channel: ChannelId, row: UnreadRow) -> Option<DeltaKind> {
        let old = self.rows.insert(channel, row);
        (old != Some(row)).then(|| delta(channel, row))
    }

    /// Queues a mark up to `id`, keeping the higher of two.
    fn queue(&mut self, channel: ChannelId, id: MessageId) {
        let at = self.queued.entry(channel).or_insert(id);
        *at = (*at).max(id);
    }

    /// `channel`, being read, shows rows up to `shown`: read it that far,
    /// and clear its badge when that is its newest message.
    pub fn sync(&mut self, channel: ChannelId, shown: Option<MessageId>) -> Option<DeltaKind> {
        if !self.is_reading(channel) {
            return None;
        }
        let row = self.rows.get(&channel).copied()?;
        let gone = self
            .gone
            .get(&channel)
            .is_some_and(|id| row.last_message == Some(*id));
        if shown.is_none() && !gone {
            return None;
        }
        if let Some(shown) = shown
            && row.last_read < Some(shown)
        {
            self.queue(channel, shown);
        }
        let mut next = UnreadRow {
            last_read: newer(row.last_read, shown),
            last_message: newer(row.last_message, shown),
            ..row
        };
        // Deleted: read as far as it, with no mark (it cannot be named).
        if gone {
            next.last_read = next.last_message;
        }
        if next.last_read >= next.last_message {
            next.unread = 0;
            next.mentions = 0;
        }
        self.set(channel, next)
    }

    /// `id` no longer exists. Kept when it is the newest message the
    /// counter of `channel` heard of.
    pub fn gone(&mut self, channel: ChannelId, id: MessageId) {
        if self.last_message(channel) == Some(id) {
            self.gone.insert(channel, id);
        }
    }

    /// Takes back the mention of `id`, if it was counted here and is still
    /// unread: the server's lower total is not replayed either.
    pub fn mention_deleted(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        if !self.counted.get_mut(&channel)?.remove(&id) {
            return None;
        }
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) {
            return None;
        }
        let mentions = row.mentions.saturating_sub(1);
        self.set(channel, UnreadRow { mentions, ..row })
    }

    /// The newest message the counter of `channel` heard of.
    pub fn last_message(&self, channel: ChannelId) -> Option<MessageId> {
        self.rows.get(&channel).and_then(|r| r.last_message)
    }

    /// The reader saw `channel` up to `id` without reaching its end: reads
    /// it that far. The counters follow with the server's `read_state`,
    /// except at the newest message, where nothing unread is left. Nothing in
    /// a held channel is.
    pub fn seen(&mut self, channel: ChannelId, id: MessageId) -> Option<DeltaKind> {
        let row = self.rows.get(&channel).copied()?;
        if row.last_read >= Some(id) || self.held.contains_key(&channel) {
            return None;
        }
        self.queue(channel, id);
        let mut next = UnreadRow {
            last_read: Some(id),
            ..row
        };
        if next.last_read >= next.last_message {
            next.unread = 0;
            next.mentions = 0;
        }
        self.set(channel, next)
    }

    /// The viewer wants `channel` read (Mark as Read), open or not: clears
    /// its badge, queues a mark up to its newest message and ends a hold.
    pub fn mark(&mut self, channel: ChannelId) -> Option<DeltaKind> {
        let held = self.held.remove(&channel).is_some();
        let row = self.rows.get(&channel).copied()?;
        if row.unread == 0 && row.mentions == 0 && !held {
            return None;
        }
        let last = row.last_message?;
        // The answer to a Mark Unread may still be on its way: the counters
        // do not show it, and this mark goes after it.
        if row.last_read < Some(last) || held {
            self.queue(channel, last);
        }
        self.set(channel, read_up_to(row, last))
    }

    /// `row` as the server sent it, less what a mark still queued reads (it
    /// was asked for while offline).
    fn less_queued(&self, channel: ChannelId, row: UnreadRow) -> UnreadRow {
        match self.queued.get(&channel) {
            Some(mark) if row.last_message <= Some(*mark) => read_up_to(row, *mark),
            _ => row,
        }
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
        let mut keep = self.threads.clone();
        for (c, row) in dms {
            keep.insert(*c);
            let row = self.less_queued(*c, capped(*row));
            out.extend(self.set(*c, row));
        }
        for c in channels {
            let Some(unread) = c.unread_count else {
                continue;
            };
            keep.insert(c.id);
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
        self.held.retain(|c, _| keep.contains(c));
        self.counted.clear();
        self.ahead.clear();
        self.before_follow.clear();
        out
    }

    /// Seeds or replaces one conversation's counters (a DM that opened, or
    /// a fresh DM list).
    pub fn seed(&mut self, channel: ChannelId, row: UnreadRow) -> Option<DeltaKind> {
        self.set(channel, capped(row))
    }

    /// New panes; [`Self::sync`] then reads the channel being read.
    pub fn set_panes(&mut self, panes: ReadPanes) {
        self.panes = panes;
        self.held.retain(|c, away| {
            *away |= !panes.is_reading(*c);
            panes.is_live(*c)
        });
    }

    /// `channel`, on screen, is being marked unread: until the hold ends
    /// nothing in it is read, and a mark not sent yet is withdrawn.
    pub fn hold(&mut self, channel: ChannelId) {
        match self.queued.remove(&channel) {
            Some(id) => self.withdrawn.insert(channel, id),
            None => self.withdrawn.remove(&channel),
        };
        self.repeats.remove(&channel);
        self.sent.remove(&channel);
        if self.panes.is_live(channel) {
            self.held.insert(channel, !self.panes.is_reading(channel));
        }
    }

    /// Another server is on screen: the reader left every held channel.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// The mark did not happen: what is on screen counts as read again.
    pub fn release(&mut self, channel: ChannelId) {
        self.held.remove(&channel);
        if let Some(id) = self.withdrawn.remove(&channel) {
            self.queue(channel, id);
        }
    }

    /// The conversations being read (main pane, DM popup, thread).
    pub fn reading(&self) -> impl Iterator<Item = ChannelId> + '_ {
        let on_screen = self.panes.reading.iter().flatten().copied();
        on_screen.filter(|c| !self.held.contains_key(c))
    }

    /// Whether `channel` is being read.
    pub fn is_reading(&self, channel: ChannelId) -> bool {
        self.panes.is_reading(channel) && !self.held.contains_key(&channel)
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
        let Some(row) = self.rows.get(&c).copied() else {
            self.note_before_follow(c, |row| {
                row.last_message = newer(row.last_message, Some(m.id));
                if mine {
                    row.last_read = newer(row.last_read, Some(m.id));
                    row.mentions = 0;
                }
            });
            return None;
        };
        if row.last_message >= Some(m.id) {
            return None;
        }
        let back = self.held.get(&c) == Some(&true) && self.panes.is_reading(c);
        if mine || back {
            self.held.remove(&c);
        }
        let mut next = UnreadRow {
            last_message: Some(m.id),
            ..row
        };
        if mine {
            // Sending reads the channel up to the message.
            next.last_read = Some(m.id);
            next.unread = 0;
            next.mentions = 0;
            self.ahead.remove(&c);
        } else if !self.reads(c) {
            next.unread = next.unread.saturating_add(1).min(UNREAD_CAP);
            if mention {
                match self.ahead.get_mut(&c) {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => next.mentions = next.mentions.saturating_add(1),
                }
                self.counted.entry(c).or_default().insert(m.id);
            }
        }
        self.set(c, next)
    }

    /// `read_state`: replaces pointer and counters; the channel being read
    /// keeps no badge.
    pub fn read_state(&mut self, r: &ReadState) -> Vec<DeltaKind> {
        let c = r.channel_id;
        let Some(row) = self.rows.get(&c).copied() else {
            self.before_follow.remove(&c);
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
        if self.reads(channel) {
            return Vec::new();
        }
        let Some(row) = self.rows.get(&channel).copied() else {
            self.note_before_follow(channel, |row| row.mentions = count);
            return Vec::new();
        };
        self.counted.remove(&channel);
        let rise = count.saturating_sub(row.mentions);
        if rise > 0 && !self.panes.is_live(channel) {
            let ahead = self.ahead.entry(channel).or_default();
            *ahead = ahead.saturating_add(rise);
        } else if count < row.mentions {
            self.ahead.remove(&channel);
        }
        self.set(
            channel,
            UnreadRow {
                mentions: count,
                ..row
            },
        )
        .into_iter()
        .collect()
    }

    /// `channel_activity`: one more unread message per entry newer than
    /// what the channel knows. Live channels count their own messages.
    pub fn activity(&mut self, entries: &[ActivityEntry]) -> Vec<DeltaKind> {
        let mut out = Vec::new();
        for e in entries {
            let c = e.channel_id;
            if self.panes.is_live(c) {
                continue;
            }
            let Some(row) = self.rows.get(&c).copied() else {
                self.note_before_follow(c, |row| {
                    row.last_message = newer(row.last_message, Some(e.message_id));
                });
                continue;
            };
            if row.last_message >= Some(e.message_id) {
                continue;
            }
            self.ahead.remove(&c);
            let next = UnreadRow {
                unread: row.unread.saturating_add(1).min(UNREAD_CAP),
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
        self.behind.remove(&channel);
        self.gone.remove(&channel);
        self.counted.remove(&channel);
        self.ahead.remove(&channel);
        self.queued.remove(&channel);
        self.repeats.remove(&channel);
        self.sent.remove(&channel);
        self.held.remove(&channel);
        self.withdrawn.remove(&channel);
    }

    /// When queued marks may go out, or a written one has waited long enough
    /// for its answer.
    pub fn next_mark_at(&self) -> Option<Instant> {
        let queued = (!self.queued.is_empty()).then(|| {
            self.last_mark
                .map_or_else(Instant::now, |t| t + MARK_INTERVAL)
        });
        let unanswered = (self.sent.values().filter(|s| !s.repeat))
            .map(|s| s.at + MARK_ANSWER)
            .min();
        queued.into_iter().chain(unanswered).min()
    }

    /// The marks to send at `now`: up to [`MARK_BATCH`] queued channels,
    /// or nothing before [`MARK_INTERVAL`] has passed since the last batch.
    /// A mark nothing answered is one of them, once.
    pub fn take_marks(&mut self, now: Instant) -> Vec<(ChannelId, MessageId)> {
        let unanswered: Vec<(ChannelId, MessageId)> = (self.sent.iter())
            .filter(|(_, s)| !s.repeat && s.at + MARK_ANSWER <= now)
            .map(|(c, s)| (*c, s.id))
            .collect();
        for (c, id) in unanswered {
            self.requeue(c, id);
            self.repeats.insert(c);
        }
        if self.queued.is_empty() || self.last_mark.is_some_and(|t| now < t + MARK_INTERVAL) {
            return Vec::new();
        }
        self.last_mark = Some(now);
        self.take(MARK_BATCH, now)
    }

    /// The marks to send before closing, without waiting for the interval,
    /// and no more than the server takes in one second. A batch sent just
    /// before counts against that, so some may still be dropped.
    pub fn take_last_marks(&mut self) -> Vec<(ChannelId, MessageId)> {
        self.take(MARK_BURST, Instant::now())
    }

    fn take(&mut self, limit: usize, now: Instant) -> Vec<(ChannelId, MessageId)> {
        let mut out = Vec::new();
        while out.len() < limit {
            let Some((c, id)) = self.queued.pop_first() else {
                break;
            };
            let repeat = self.repeats.remove(&c);
            self.sent.insert(
                c,
                SentMark {
                    id,
                    at: now,
                    repeat,
                },
            );
            out.push((c, id));
        }
        out
    }

    /// A written mark may not have arrived: queue it again. The server only
    /// moves a pointer forward, so a repeat is harmless.
    pub fn connection_lost(&mut self) {
        for (c, mark) in std::mem::take(&mut self.sent) {
            self.requeue(c, mark.id);
        }
    }

    /// A mark that could not be written goes back in the queue.
    pub fn requeue(&mut self, channel: ChannelId, id: MessageId) {
        self.sent.remove(&channel);
        if self.rows.contains_key(&channel) && !self.held.contains_key(&channel) {
            self.queue(channel, id);
        }
    }
}

#[cfg(test)]
mod tests;
