//! What two devices of one account show, compared: a session that stayed has
//! to show what a fresh sign-in shows, whatever happened to it meanwhile.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Debug, Write as _};
use std::sync::Arc;

use owncord_core::rows::{DmRow, MemberRow, PresenceRow};
use owncord_core::threads::ThreadRow;
use owncord_core::{DeltaView, MessageKey, MessageRow, ReplySnippet, VoiceRoom, WindowKey};
use owncord_proto::payloads::UserStatus;
use owncord_proto::{ChannelId, UserId};

/// Each list the two show differently, as text. The server tells of a new
/// account when it first connects, so one that only the fresh device knows
/// and that is offline is left out.
pub fn lists(stayed: &DeltaView, fresh: &DeltaView) -> Vec<String> {
    let mut out = Differences::default();
    let (a, b) = (stayed, fresh);
    out.compare("channels", &a.channels, &b.channels);
    out.compare("categories", &a.categories, &b.categories);
    out.compare("DMs", &dms(a), &dms(b));
    out.compare("DM requests", &a.dm_requests, &b.dm_requests);
    let never_seen = |id: &UserId| {
        let offline = (b.presence.get(id)).is_none_or(|p| p.status == UserStatus::Offline);
        offline && !a.members.contains_key(id)
    };
    out.rows("members", &a.members, &b.members, never_seen, member);
    let ends = same_ends(&a.presence, &b.presence);
    out.rows("presence", &ends, &b.presence, never_seen, presence);
    out.compare("roles", &a.roles, &b.roles);
    out.compare("timeouts", &a.timeouts, &b.timeouts);
    out.compare("blocked users", &a.blocks, &b.blocks);
    out.compare("sidebar pins", &a.sidebar_pins, &b.sidebar_pins);
    out.compare("voice", &a.voice, &b.voice);
    out.compare("voice sessions", &rooms(a), &rooms(b));
    out.compare("emoji", &a.emoji, &b.emoji);
    out.compare("stickers", &a.stickers, &b.stickers);
    out.compare("policies", &a.policies, &b.policies);
    out.0
}

/// The threads of a channel both have open that the two show differently. A
/// device learns of a thread from the message it was started on, so one whose
/// message was deleted is left out. One not known to be followed counts as
/// not followed.
pub fn threads(stayed: &DeltaView, fresh: &DeltaView, channel: ChannelId) -> Vec<String> {
    let there: BTreeSet<_> = (fresh.windows.get(&WindowKey(channel)).into_iter().flatten())
        .map(|m| m.key)
        .collect();
    let known = |v: &DeltaView| -> Vec<ThreadRow> {
        (v.threads.iter().filter(|t| t.parent == channel))
            .filter(|t| {
                t.starter
                    .is_some_and(|m| there.contains(&MessageKey::Server(m)))
            })
            .map(|t| {
                let mut row = (**t).clone();
                row.following.get_or_insert(false);
                row
            })
            .collect()
    };
    let mut out = Differences::default();
    out.compare("threads", &known(stayed), &known(fresh));
    out.0
}

/// The unread counters the two show differently. DM messages reach every
/// device, so a DM's count is exact. A channel that is not open is only
/// hinted at: several new messages may be one hint, and none says that a
/// message was deleted. So there it counts whether anything is unread, and a
/// thread with nothing unread may as well have no counter. A channel or DM
/// that is `unsure` is left out.
pub fn unread(
    stayed: &DeltaView,
    fresh: &DeltaView,
    unsure: impl Fn(ChannelId) -> bool,
) -> Vec<String> {
    let mut out = Differences::default();
    let channels = |v: &DeltaView| -> BTreeMap<ChannelId, bool> {
        let is_dm = |c| v.dms.iter().any(|dm| dm.id == c);
        let is_channel = |c| v.channels.iter().any(|row| row.id == c);
        (v.unread.iter().filter(|(c, _)| !unsure(**c) && !is_dm(**c)))
            .filter(|(c, row)| row.unread > 0 || is_channel(**c))
            .map(|(c, row)| (*c, row.unread > 0))
            .collect()
    };
    let something = "channels with something unread";
    out.compare(something, &channels(stayed), &channels(fresh));
    let counts = |v: &DeltaView| -> BTreeMap<ChannelId, (u32, u32)> {
        let count = |c| v.unread.get(&c).map(|row| (row.unread, row.mentions));
        (v.dms.iter().filter(|dm| !unsure(dm.id)))
            .filter_map(|dm| Some((dm.id, count(dm.id)?)))
            .collect()
    };
    out.compare("unread in DMs", &counts(stayed), &counts(fresh));
    let mentions = |v: &DeltaView| -> BTreeMap<ChannelId, u32> {
        let counted = v.unread.iter().filter(|(_, row)| row.mentions > 0);
        counted.map(|(c, row)| (*c, row.mentions)).collect()
    };
    out.compare("mentions", &mentions(stayed), &mentions(fresh));
    out.0
}

/// The messages the two show differently in a channel both have open. The
/// one that stayed may have read further back.
pub fn messages(stayed: &DeltaView, fresh: &DeltaView, channel: ChannelId) -> Vec<String> {
    let rows = |v: &DeltaView| -> Vec<String> {
        let window = v.windows.get(&WindowKey(channel));
        window.into_iter().flatten().map(|m| message(m)).collect()
    };
    let (a, b) = (rows(stayed), rows(fresh));
    let both = match b.len() {
        0 => &a[..],
        n => &a[a.len().saturating_sub(n)..],
    };
    if both == b {
        return Vec::new();
    }
    let mut out = format!("channel {channel:?}, messages:");
    for (who, mine, theirs) in [("stayed", both, &b[..]), ("fresh", &b[..], both)] {
        for row in mine.iter().filter(|row| !theirs.contains(row)) {
            let _ = write!(out, "\n  only {who}: {row}");
        }
    }
    vec![out]
}

#[derive(Default)]
struct Differences(Vec<String>);

impl Differences {
    fn compare<T: Debug + PartialEq>(&mut self, what: &str, stayed: &T, fresh: &T) {
        if stayed != fresh {
            let line = format!("{what}\n  stayed: {stayed:?}\n  fresh:  {fresh:?}");
            self.0.push(line);
        }
    }

    /// The rows of a map the two show differently.
    fn rows<K: Debug + Ord, V>(
        &mut self,
        what: &str,
        stayed: &BTreeMap<K, Arc<V>>,
        fresh: &BTreeMap<K, Arc<V>>,
        without: impl Fn(&K) -> bool,
        text: fn(&V) -> String,
    ) {
        let keys: BTreeSet<_> = stayed.keys().chain(fresh.keys()).collect();
        for key in keys.into_iter().filter(|k| !without(k)) {
            let row = |of: &BTreeMap<K, Arc<V>>| of.get(key).map(|v| text(v));
            self.compare(&format!("{what} {key:?}"), &row(stayed), &row(fresh));
        }
    }
}

fn member(m: &MemberRow) -> String {
    format!(
        "{:?} {:?} {:?} roles {:?} {:?} about {:?} banner {:?} {:?} since {:?} key {:?}",
        m.username,
        m.display_name,
        m.avatar,
        m.role_ids,
        m.top_role,
        m.about,
        m.banner,
        m.banner_color,
        m.created_at,
        m.identity_public_key
    )
}

/// How much later than the device that set it the server may let a custom
/// status end: the time goes out in whole seconds, rounded up, and counts from
/// when the server has it.
const END_SLACK_MS: i64 = 3_000;

/// `stayed`, with the end of a custom status as `fresh` has it where the two
/// differ by no more than that.
fn same_ends(
    stayed: &BTreeMap<UserId, Arc<PresenceRow>>,
    fresh: &BTreeMap<UserId, Arc<PresenceRow>>,
) -> BTreeMap<UserId, Arc<PresenceRow>> {
    let mut rows = stayed.clone();
    for (id, row) in &mut rows {
        let theirs = fresh.get(id).and_then(|p| p.custom_until_ms);
        if let (Some(mine), Some(theirs)) = (row.custom_until_ms, theirs)
            && (0..=END_SLACK_MS).contains(&(theirs - mine))
        {
            Arc::make_mut(row).custom_until_ms = Some(theirs);
        }
    }
    rows
}

/// Without when the status ends, which the device keeps to itself.
fn presence(p: &PresenceRow) -> String {
    let ends = p.custom_until_ms.map(|ms| ms / 1000);
    format!(
        "{:?} {:?} until {ends:?} {:?} {:?} mobile {}",
        p.status, p.custom_status, p.activity, p.listening, p.mobile
    )
}

/// The voice sessions, without when each started: that is on the device's
/// clock, as each connection found it to run.
fn rooms(view: &DeltaView) -> Vec<String> {
    let line = |r: &VoiceRoom| format!("{:?} {:?} {:?}", r.channel, r.status, r.status_by);
    view.voice_rooms.iter().map(line).collect()
}

/// The DMs in order, without who wrote the last line: only a device that saw
/// it arrive knows that. As text, because `Debug` of a row leaves out what
/// people wrote.
fn dms(view: &DeltaView) -> Vec<String> {
    let line = |dm: &DmRow| {
        let peers: Vec<_> = (dm.peers.iter())
            .map(|p| (p.id, &p.username, &p.display_name, &p.avatar))
            .collect();
        format!(
            "{:?} {:?} {:?} {:?} {:?} {:?} at {:?}: {:?}",
            dm.id,
            dm.name,
            dm.owner,
            dm.icon,
            peers,
            dm.last_message,
            dm.last_at,
            dm.preview.text()
        )
    };
    view.dms.iter().map(|dm| line(dm)).collect()
}

/// A message as text, for the same reason. Left out: what only the device
/// that sent it or saw it arrive knows.
fn message(m: &MessageRow) -> String {
    let reply = m.reply.as_ref().map(|r| {
        let gone = r.snippet == Some(ReplySnippet::Deleted);
        (r.id, if gone { "deleted" } else { "there" })
    });
    format!(
        "{:?} {:?} {:?} {:?} at {:?} edited {:?} pinned {} reply {:?} reactions {:?} \
         thread {:?} files {} {:?}",
        m.key,
        m.author,
        m.author_name,
        m.content,
        m.timestamp,
        m.edited_at,
        m.pinned,
        reply,
        m.reactions,
        m.thread,
        m.attachments.len(),
        m.state
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A view with one member whose custom status ends at `end`.
    fn view(end: Option<i64>) -> DeltaView {
        let mut row = PresenceRow::new(UserStatus::Dnd);
        row.custom_status = Some("busy".into());
        row.custom_until_ms = end;
        let mut view = DeltaView::default();
        view.presence.insert(UserId::new(2).unwrap(), Arc::new(row));
        view
    }

    #[test]
    fn a_custom_status_may_end_a_moment_later_on_the_server() {
        let same = |a, b| lists(&view(a), &view(b)).is_empty();
        assert!(same(Some(1_914_999), Some(1_915_000)));
        assert!(same(Some(1_914_001), Some(1_917_000)));
        assert!(!same(Some(1_914_000), Some(1_918_000)));
        assert!(!same(Some(1_915_000), Some(1_914_999)), "never earlier");
        assert!(!same(Some(1_914_000), None));
        assert!(!same(None, Some(1_914_000)));
    }
}
