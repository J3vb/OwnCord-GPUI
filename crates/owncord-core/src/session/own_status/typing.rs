//! The viewer's own `typing_start`: when the next one may go out.

use owncord_proto::ChannelId;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::time::Instant;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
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
}
