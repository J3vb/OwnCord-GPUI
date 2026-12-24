//! The call the user was in a moment ago.

use std::time::{Duration, Instant};

use owncord_client::types::{ChannelId, SessionId};

use super::VoiceCall;

/// The server takes the user out of a group and ends their call in it one
/// after the other: apart by less than this it is one event.
const ONE_EVENT: Duration = Duration::from_secs(2);

impl VoiceCall {
    /// The call is in `place` at `now`.
    pub(super) fn moved_to(&mut self, place: Option<(SessionId, ChannelId)>, now: Instant) {
        let from = self.since.map(|(s, c, _)| (s, c));
        if place == from {
            return;
        }
        if let Some((s, c)) = from {
            self.ended = Some((s, c, now));
        }
        self.since = place.map(|(s, c)| (s, c, now));
    }

    /// Whether the user is in the call of `channel`, or was a moment before
    /// `now`.
    pub fn was_in(&self, session: SessionId, channel: ChannelId, now: Instant) -> bool {
        self.place() == Some((session, channel))
            || self.ended.is_some_and(|(s, c, at)| {
                (s, c) == (session, channel) && now.saturating_duration_since(at) < ONE_EVENT
            })
    }
}
