//! Who is typing where (protocol.md "Typing Indicators"). `typing` frames
//! are not replayed and carry no "stopped" event: an entry lives
//! [`TYPING_TTL`] after the user's last frame, as in the current client,
//! and ends early when their message arrives, they are banned, or a
//! `ready` replaces the session's state.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use owncord_proto::{ChannelId, UserId};
use tokio::time::Instant;

use crate::delta::DeltaKind;

/// How long one `typing` frame shows the user as typing. The server lets a
/// client send one per 3 s, so a user who keeps typing stays shown.
pub const TYPING_TTL: Duration = Duration::from_secs(5);

/// Channels holding more typers than this keep the newest (a flood of
/// frames cannot grow the state without bound).
const MAX_TYPERS_PER_CHANNEL: usize = 32;

/// The least time between two `typing_start` frames for one channel: the
/// server drops one that comes within 3 s of the last, so a little more.
pub const TYPING_SEND_INTERVAL: Duration = Duration::from_millis(3200);

/// When the viewer's own `typing_start` last went out, per channel.
#[derive(Debug, Default)]
pub struct TypingOut {
    sent: BTreeMap<ChannelId, Instant>,
}

impl TypingOut {
    /// Whether a `typing_start` for `channel` may go out at `now`.
    pub fn due(&self, channel: ChannelId, now: Instant) -> bool {
        self.sent
            .get(&channel)
            .is_none_or(|t| now.saturating_duration_since(*t) >= TYPING_SEND_INTERVAL)
    }

    /// One went out at `now`.
    pub fn sent(&mut self, channel: ChannelId, now: Instant) {
        self.sent
            .retain(|_, t| now.saturating_duration_since(*t) < TYPING_SEND_INTERVAL);
        self.sent.insert(channel, now);
    }
}

/// The typing sets of one session.
#[derive(Debug, Default)]
pub struct TypingState {
    by_channel: BTreeMap<ChannelId, BTreeMap<UserId, Instant>>,
}

impl TypingState {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    fn delta(&self, channel: ChannelId) -> DeltaKind {
        let users: Vec<UserId> = self
            .by_channel
            .get(&channel)
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default();
        DeltaKind::TypingChanged {
            channel,
            users: Arc::from(users),
        }
    }

    /// A `typing` frame at `now`. A frame from a user already typing only
    /// moves their expiry and emits nothing.
    pub fn typing(&mut self, channel: ChannelId, user: UserId, now: Instant) -> Vec<DeltaKind> {
        let set = self.by_channel.entry(channel).or_default();
        let new = set.insert(user, now + TYPING_TTL).is_none();
        if set.len() > MAX_TYPERS_PER_CHANNEL
            && let Some(oldest) = set
                .iter()
                .filter(|(u, _)| **u != user)
                .min_by_key(|(_, at)| **at)
                .map(|(u, _)| *u)
        {
            set.remove(&oldest);
        }
        if new {
            vec![self.delta(channel)]
        } else {
            Vec::new()
        }
    }

    /// The user stopped typing in `channel` (their message arrived).
    pub fn stopped(&mut self, channel: ChannelId, user: UserId) -> Vec<DeltaKind> {
        let Some(set) = self.by_channel.get_mut(&channel) else {
            return Vec::new();
        };
        if set.remove(&user).is_none() {
            return Vec::new();
        }
        if set.is_empty() {
            self.by_channel.remove(&channel);
        }
        vec![self.delta(channel)]
    }

    /// The user left the server: they stop typing everywhere.
    pub fn user_gone(&mut self, user: UserId) -> Vec<DeltaKind> {
        let channels: Vec<ChannelId> = self
            .by_channel
            .iter()
            .filter(|(_, s)| s.contains_key(&user))
            .map(|(c, _)| *c)
            .collect();
        channels
            .into_iter()
            .flat_map(|c| self.stopped(c, user))
            .collect()
    }

    /// The channel is gone: its set goes without a delta (the channel's
    /// own removal delta covers it). Returns whether anyone was typing.
    pub fn channel_gone(&mut self, channel: ChannelId) -> bool {
        self.by_channel.remove(&channel).is_some()
    }

    /// Clears every set (a `ready`).
    pub fn clear(&mut self) -> Vec<DeltaKind> {
        let channels: Vec<ChannelId> = self.by_channel.keys().copied().collect();
        self.by_channel.clear();
        channels.into_iter().map(|c| self.delta(c)).collect()
    }

    /// Drops entries whose time is up at `now`.
    pub fn expire(&mut self, now: Instant) -> Vec<DeltaKind> {
        let mut changed = Vec::new();
        for (c, set) in &mut self.by_channel {
            let before = set.len();
            set.retain(|_, at| *at > now);
            if set.len() != before {
                changed.push(*c);
            }
        }
        self.by_channel.retain(|_, s| !s.is_empty());
        changed.into_iter().map(|c| self.delta(c)).collect()
    }

    /// When the next entry ends, if any.
    pub fn next_expiry(&self) -> Option<Instant> {
        self.by_channel
            .values()
            .flat_map(|s| s.values().copied())
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }
    fn u(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }
    fn users(d: &DeltaKind) -> Vec<i64> {
        match d {
            DeltaKind::TypingChanged { users, .. } => users.iter().map(|u| u.get()).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_heartbeat_extends_without_a_delta_and_expiry_ends_it() {
        let mut t = TypingState::new();
        let t0 = Instant::now();
        assert_eq!(users(&t.typing(c(1), u(2), t0)[0]), vec![2]);
        assert!(t.typing(c(1), u(2), t0 + Duration::from_secs(3)).is_empty());
        assert_eq!(t.next_expiry(), Some(t0 + Duration::from_secs(8)));
        assert!(t.expire(t0 + Duration::from_secs(6)).is_empty());
        let d = t.expire(t0 + Duration::from_secs(8));
        assert_eq!(users(&d[0]), Vec::<i64>::new());
        assert_eq!(t.next_expiry(), None);
    }

    #[test]
    fn a_message_or_ban_stops_it_and_ready_clears_everything() {
        let mut t = TypingState::new();
        let t0 = Instant::now();
        t.typing(c(1), u(2), t0);
        t.typing(c(1), u(3), t0);
        t.typing(c(4), u(2), t0);
        assert_eq!(users(&t.stopped(c(1), u(3))[0]), vec![2]);
        assert!(t.stopped(c(1), u(3)).is_empty());
        assert_eq!(t.user_gone(u(2)).len(), 2);
        t.typing(c(5), u(9), t0);
        let d = t.clear();
        assert_eq!(d.len(), 1);
        assert_eq!(t.next_expiry(), None);
    }

    #[test]
    fn own_typing_goes_out_once_an_interval_per_channel() {
        let mut o = TypingOut::default();
        let t0 = Instant::now();
        assert!(o.due(c(1), t0));
        o.sent(c(1), t0);
        assert!(!o.due(c(1), t0 + Duration::from_millis(2999)));
        assert!(o.due(c(2), t0), "another channel has its own budget");
        assert!(o.due(c(1), t0 + TYPING_SEND_INTERVAL));
        o.sent(c(2), t0 + TYPING_SEND_INTERVAL);
        assert_eq!(o.sent.len(), 1, "old stamps go");
    }

    #[test]
    fn a_flood_keeps_the_set_bounded() {
        let mut t = TypingState::new();
        let t0 = Instant::now();
        for i in 1..=100 {
            t.typing(
                c(1),
                u(i),
                t0 + Duration::from_millis(u64::try_from(i).unwrap()),
            );
        }
        let d = t.typing(c(1), u(500), t0 + Duration::from_secs(1));
        assert_eq!(users(&d[0]).len(), MAX_TYPERS_PER_CHANNEL);
        assert!(!users(&d[0]).contains(&1));
    }

    #[test]
    fn a_full_set_keeps_the_newcomer_on_a_tie() {
        let mut t = TypingState::new();
        let t0 = Instant::now();
        for i in 2..=33 {
            t.typing(c(1), u(i), t0);
        }
        let d = t.typing(c(1), u(1), t0);
        let now = users(&d[0]);
        assert_eq!(now.len(), MAX_TYPERS_PER_CHANNEL);
        assert!(now.contains(&1));
    }
}
