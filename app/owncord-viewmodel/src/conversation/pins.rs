//! Which channels' pins changed (UI-29): a counter per channel that a
//! pins list compares to know it must read the pins again.

use std::collections::HashMap;

use owncord_client::types::{ChannelId, SessionId};

/// A change counter per channel; the pins themselves are read on demand.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PinChanges {
    counts: HashMap<(SessionId, ChannelId), u64>,
}

impl PinChanges {
    /// No changes seen.
    pub fn new() -> Self {
        Self::default()
    }

    /// How many pin changes `channel` of `session` has had.
    pub fn count(&self, session: SessionId, channel: ChannelId) -> u64 {
        self.counts.get(&(session, channel)).copied().unwrap_or(0)
    }

    /// Notes a pin change in `channel`.
    pub fn changed(&mut self, session: SessionId, channel: ChannelId) {
        *self.counts.entry((session, channel)).or_default() += 1;
    }

    /// Forgets an ended session.
    pub fn session_ended(&mut self, session: SessionId) {
        self.counts.retain(|(s, _), _| *s != session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_per_channel_and_end_with_the_session() {
        let (s1, s2) = (SessionId::new(1).unwrap(), SessionId::new(2).unwrap());
        let (a, b) = (ChannelId::new(1).unwrap(), ChannelId::new(2).unwrap());
        let mut p = PinChanges::new();
        p.changed(s1, a);
        p.changed(s1, a);
        p.changed(s2, b);
        assert_eq!((p.count(s1, a), p.count(s1, b), p.count(s2, b)), (2, 0, 1));
        p.session_ended(s1);
        assert_eq!((p.count(s1, a), p.count(s2, b)), (0, 1));
    }
}
