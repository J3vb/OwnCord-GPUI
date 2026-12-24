//! Which rows of a window stand under one author and one day.
//!
//! The grouping rule is ported from J3vb/OwnCord
//! `Client/src/features/messaging/formatting.ts` (`shouldGroup`,
//! `GROUP_THRESHOLD_MS`; AGPL-3.0): the same author, and less than seven
//! minutes after the previous row.

use jiff::Timestamp;
use owncord_client::types::Byline;

use super::{GROUP_THRESHOLD_MS, WindowRow};

pub(crate) fn parse_ms(ts: &str) -> Option<i64> {
    ts.parse::<Timestamp>().ok().map(Timestamp::as_millisecond)
}

/// `row` falls on another local day than `prev` (both times known).
pub(super) fn new_day(prev: &WindowRow, row: &WindowRow) -> bool {
    match (prev.local_time, row.local_time) {
        (Some(a), Some(b)) => a.date() != b.date(),
        _ => false,
    }
}

pub(super) fn groups_with(prev: &WindowRow, row: &WindowRow) -> bool {
    // A reply carries its quote above the head, so it starts a group.
    if row.row.reply.is_some() {
        return false;
    }
    // A row the server wrote from a kind (a group DM event, a pin) is a
    // line of its own: it never joins a group, and the next message does
    // not join it.
    if row.row.kind.is_some() || prev.row.kind.is_some() {
        return false;
    }
    match (prev.ms, row.ms) {
        (Some(a), Some(b)) => {
            // Webhook posts and imported messages of different names can
            // share an account.
            prev.row.author == row.row.author
                && prev.row.byline == row.row.byline
                && (row.row.byline == Byline::Member || prev.row.author_name == row.row.author_name)
                && b.saturating_sub(a) < GROUP_THRESHOLD_MS
        }
        _ => false,
    }
}
