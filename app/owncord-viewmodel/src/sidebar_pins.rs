//! The channels and DMs the viewer pinned in their own sidebar, per
//! session (D-370). The list is the server's: whole, oldest pin first, the
//! same on every device. A server without them pins nothing.
//!
//! An entity of its own, so a pin wakes the lists that sort by it and
//! nothing else.

use std::collections::HashMap;
use std::sync::Arc;

use owncord_client::types::{ChannelId, Delta, DeltaKind, SessionId};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Pins {
    supported: bool,
    channels: Arc<[ChannelId]>,
}

/// The sidebar pins, by session.
#[derive(Debug, Default)]
pub struct SidebarPins {
    sessions: HashMap<SessionId, Pins>,
}

impl SidebarPins {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `session`'s server keeps pins (only then is "Pin" offered).
    pub fn supported(&self, session: SessionId) -> bool {
        self.sessions.get(&session).is_some_and(|p| p.supported)
    }

    /// `session`'s pinned channels and DMs, oldest pin first; empty when
    /// the server does not keep pins.
    pub fn channels(&self, session: SessionId) -> &[ChannelId] {
        self.sessions
            .get(&session)
            .filter(|p| p.supported)
            .map_or(&[], |p| &p.channels)
    }

    /// Whether `channel` is pinned.
    pub fn is_pinned(&self, session: SessionId, channel: ChannelId) -> bool {
        self.channels(session).contains(&channel)
    }

    /// Splits `items` into the pinned ones, in the order they were pinned,
    /// and the rest in their own order. A pin with no item is skipped.
    pub fn split<T>(
        &self,
        session: SessionId,
        items: impl IntoIterator<Item = T>,
        id: impl Fn(&T) -> ChannelId,
    ) -> (Vec<T>, Vec<T>) {
        let order = self.channels(session);
        let place = |item: &T| order.iter().position(|c| *c == id(item));
        let (mut pinned, rest): (Vec<T>, Vec<T>) =
            items.into_iter().partition(|i| place(i).is_some());
        pinned.sort_by_key(place);
        (pinned, rest)
    }

    /// Applies `delta`; returns whether anything a list shows changed.
    pub fn apply(&mut self, delta: &Delta) -> bool {
        let session = delta.session_id;
        match &delta.kind {
            DeltaKind::SidebarPinsChanged { channels } => {
                let p = self.sessions.entry(session).or_default();
                if p.channels == *channels {
                    return false;
                }
                p.channels = Arc::clone(channels);
                p.supported
            }
            DeltaKind::PoliciesChanged { policies } => {
                let p = self.sessions.entry(session).or_default();
                let changed = p.supported != policies.sidebar_pins;
                p.supported = policies.sidebar_pins;
                changed
            }
            DeltaKind::SessionEnded => self.sessions.remove(&session).is_some_and(|p| p.supported),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::{Rev, ServerPolicies};

    fn s(n: u64) -> SessionId {
        SessionId::new(n).unwrap()
    }

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }

    fn delta(session: SessionId, kind: DeltaKind) -> Delta {
        Delta {
            session_id: session,
            rev: Rev::default(),
            kind,
        }
    }

    fn list(session: SessionId, ids: &[i64]) -> Delta {
        let channels = ids.iter().copied().map(ch).collect();
        delta(session, DeltaKind::SidebarPinsChanged { channels })
    }

    fn support(session: SessionId, on: bool) -> Delta {
        let mut policies = ServerPolicies::default();
        policies.sidebar_pins = on;
        let policies = Arc::new(policies);
        delta(session, DeltaKind::PoliciesChanged { policies })
    }

    #[test]
    fn a_list_shows_only_where_the_server_keeps_pins() {
        let mut p = SidebarPins::new();
        assert!(!p.apply(&list(s(1), &[4])), "nothing to draw yet");
        assert!(!p.is_pinned(s(1), ch(4)));
        assert!(p.apply(&support(s(1), true)));
        assert!(p.is_pinned(s(1), ch(4)));
        assert!(!p.supported(s(2)), "another session has its own answer");
        assert!(p.apply(&list(s(1), &[4, 2])));
        assert!(!p.apply(&list(s(1), &[4, 2])), "the same list");
        assert!(p.apply(&support(s(1), false)));
        assert_eq!(p.channels(s(1)), []);
    }

    #[test]
    fn pinned_items_come_out_in_pin_order_and_the_rest_in_theirs() {
        let mut p = SidebarPins::new();
        p.apply(&support(s(1), true));
        p.apply(&list(s(1), &[5, 99, 2]));
        let (pinned, rest) = p.split(s(1), [1, 2, 3, 4, 5], |n| ch(*n));
        assert_eq!(pinned, [5, 2]);
        assert_eq!(rest, [1, 3, 4]);
    }

    #[test]
    fn an_ended_session_forgets_its_pins() {
        let mut p = SidebarPins::new();
        p.apply(&support(s(1), true));
        p.apply(&list(s(1), &[1]));
        assert!(p.apply(&delta(s(1), DeltaKind::SessionEnded)));
        assert!(!p.supported(s(1)));
        assert_eq!(p.channels(s(1)), []);
    }
}
