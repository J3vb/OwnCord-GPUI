//! The question where the key of the user's calls is kept, for a join that
//! waits for it (UI-185).

use owncord_client::types::{ChannelId, SessionId};

use super::VoiceCall;

/// How a call is joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinBy {
    /// A voice channel.
    Channel,
    /// The call of a DM that rings, or goes on.
    Answer,
    /// The same with the camera on.
    VideoAnswer,
    /// A DM that is called.
    Ring,
    /// The same with the camera on.
    VideoRing,
}

/// A join that waits until the user says where their key is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdentityAsk {
    /// The channel's session.
    pub session: SessionId,
    /// The channel.
    pub channel: ChannelId,
    /// How the join goes on.
    pub by: JoinBy,
    /// The key is being made.
    pub busy: bool,
    /// It could not be kept.
    pub failed: bool,
}

impl VoiceCall {
    /// The question, while it is up.
    pub fn identity_ask(&self) -> Option<IdentityAsk> {
        self.identity_ask
    }

    /// The join of `channel` waits for the user's answer.
    pub fn ask_identity(&mut self, session: SessionId, channel: ChannelId, by: JoinBy) {
        self.identity_ask = Some(IdentityAsk {
            session,
            channel,
            by,
            busy: false,
            failed: false,
        });
    }

    /// The user said yes. Returns the question, once.
    pub fn identity_chosen(&mut self) -> Option<IdentityAsk> {
        let ask = self.identity_ask.as_mut().filter(|a| !a.busy)?;
        (ask.busy, ask.failed) = (true, false);
        Some(*ask)
    }

    /// The key of `session` is kept now, or it could not be. Returns the
    /// join that goes on: none when the user closed the question meanwhile.
    pub fn identity_answered(&mut self, session: SessionId, kept: bool) -> Option<IdentityAsk> {
        if kept {
            return (self.identity_ask).take_if(|a| a.busy && a.session == session);
        }
        if let Some(ask) = self.identity_ask.as_mut().filter(|a| a.session == session) {
            (ask.busy, ask.failed) = (false, true);
        }
        None
    }

    /// The dialog is gone.
    pub fn identity_closed(&mut self) {
        // Not when the join goes on.
        if self.identity_ask.take().is_some() {
            self.watch_next = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (SessionId, ChannelId) {
        (SessionId::new(1).unwrap(), ChannelId::new(10).unwrap())
    }

    #[test]
    fn a_join_goes_on_once_its_key_is_kept() {
        let (session, channel) = ids();
        let mut call = VoiceCall::new();
        call.ask_identity(session, channel, JoinBy::Answer);
        let chosen = call.identity_chosen().unwrap();
        assert_eq!((chosen.channel, chosen.by), (channel, JoinBy::Answer));
        assert_eq!(call.identity_chosen(), None, "a second press");

        assert_eq!(call.identity_answered(session, false), None);
        let ask = call.identity_ask().unwrap();
        assert!(ask.failed && !ask.busy);
        assert!(call.identity_chosen().is_some_and(|a| !a.failed));
        assert_eq!(call.identity_answered(session, true).unwrap().by, chosen.by);
        assert_eq!(call.identity_ask(), None);
    }

    /// A no, also while the key is made, and the end of the session both end
    /// the join.
    #[test]
    fn a_closed_question_joins_nothing() {
        let (session, channel) = ids();
        for end in [VoiceCall::identity_closed, |c: &mut VoiceCall| {
            c.session_ended(ids().0);
        }] {
            let mut call = VoiceCall::new();
            call.ask_identity(session, channel, JoinBy::Channel);
            assert!(call.identity_chosen().is_some());
            end(&mut call);
            assert_eq!(call.identity_ask(), None);
            assert_eq!(call.identity_answered(session, true), None);
            assert_eq!(call.identity_answered(session, false), None);
        }
        // Another session's answer is not this one's.
        let mut call = VoiceCall::new();
        call.ask_identity(session, channel, JoinBy::Channel);
        assert!(call.identity_chosen().is_some());
        assert_eq!(
            call.identity_answered(SessionId::new(2).unwrap(), true),
            None
        );
        assert!(call.identity_ask().is_some_and(|a| a.busy));
    }
}
