//! Whose video the user wants to see in the call they join.

use owncord_client::types::{ChannelId, SessionId, UserId};

use super::VoiceCall;

impl VoiceCall {
    /// Whose video goes on the stage once the user is in the call of that
    /// channel, also after its password; not when the join is refused. One
    /// waits at a time.
    pub fn watch_next(&mut self, who: Option<(SessionId, ChannelId, UserId)>) {
        self.watch_next = who;
    }

    /// Takes that person once their call is held.
    pub(crate) fn take_watch_next(&mut self) -> Option<UserId> {
        let held = self.place().filter(|_| self.held());
        let here = |w: &mut (SessionId, ChannelId, UserId)| held == Some((w.0, w.1));
        self.watch_next.take_if(here).map(|w| w.2)
    }
}
