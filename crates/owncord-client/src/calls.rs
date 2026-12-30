//! Starting a DM call and acting on people in voice.
//!
//! A DM call is a join of the DM's voice channel and, once the media is
//! connected, a ring at the others: a ring before that could be answered
//! into a call that never comes up. When the server refuses the ring
//! because the other person has not accepted the user's message request,
//! the call is left again if the user is alone in it.
//!
//! What rings, and how the user's own ring ends, arrives as
//! [`owncord_core::DeltaKind::CallsChanged`].

use owncord_core::actions::{ActionOutcome, CallAction};
use owncord_core::{SessionCommand, new_request_id};
use owncord_proto::{ChannelId, RequestId, SessionId, WsErrorCode};
use owncord_voice_api::EngineState;
use tokio::sync::oneshot;

use crate::client::ClientHandle;
use crate::error::ClientError;
use crate::voice::CallStatus;

/// How starting a DM call ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmCallOutcome {
    /// The user is in the call and the ring went out.
    Rang,
    /// The call was refused, failed or was left before it could ring (what
    /// went wrong is a [`crate::voice::VoiceNotice`]).
    NotJoined,
    /// The user is in the call, but the ring was not sent: the connection
    /// dropped, or a newer ring replaced it.
    NotRung,
    /// The server refused the ring.
    Refused {
        /// Why; [`WsErrorCode::CallRequiresAcceptance`] when the other
        /// person has not accepted the user's message request.
        code: Option<WsErrorCode>,
        /// The call was left again: nobody else was in it.
        left: bool,
    },
    /// This call is being started already.
    AlreadyCalling,
}

/// Marks a call as being started until dropped.
struct Calling<'a>(&'a ClientHandle, (SessionId, ChannelId));

impl<'a> Calling<'a> {
    fn begin(handle: &'a ClientHandle, call: (SessionId, ChannelId)) -> Option<Self> {
        let fresh = handle.calling().insert(call);
        fresh.then(|| Self(handle, call))
    }
}

impl Drop for Calling<'_> {
    fn drop(&mut self) {
        self.0.calling().remove(&self.1);
    }
}

impl ClientHandle {
    /// Calls the DM `channel`: joins its voice channel if the user is not
    /// in it, then rings the others as soon as the media is connected.
    /// Dropping the future gives up the ring, not the call.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::join_voice`].
    pub async fn start_dm_call(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<DmCallOutcome, ClientError> {
        self.call_dm((session, channel), false).await
    }

    /// The same, with the user's camera on as soon as they are in the call.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::start_dm_call`].
    pub async fn start_dm_video_call(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<DmCallOutcome, ClientError> {
        self.call_dm((session, channel), true).await
    }

    async fn call_dm(
        &self,
        (session, channel): (SessionId, ChannelId),
        camera: bool,
    ) -> Result<DmCallOutcome, ClientError> {
        // Before the join: until the server answers, a second one would
        // replace the first.
        let Some(_calling) = Calling::begin(self, (session, channel)) else {
            self.voice().camera_in(session, channel, camera);
            return Ok(DmCallOutcome::AlreadyCalling);
        };
        let join = self.join_voice(session, channel)?;
        self.voice().camera_in(session, channel, camera);
        if !self.media_connected(join).await {
            return Ok(DmCallOutcome::NotJoined);
        }
        self.ring_from(session, channel, join).await
    }

    /// Rings the others of the DM call the user is in once more.
    /// [`DmCallOutcome::NotRung`] when they are not in it.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::call_action`].
    pub async fn ring_dm_call(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<DmCallOutcome, ClientError> {
        let join = match &*self.call_status().borrow() {
            CallStatus::Held { owner, .. }
                if (owner.session_id, owner.channel) == (session, channel) =>
            {
                owner.request_id
            }
            _ => return Ok(DmCallOutcome::NotRung),
        };
        self.ring_from(session, channel, join).await
    }

    /// Rings in the call that `join` asked for, and leaves it when the
    /// other person cannot be called yet.
    async fn ring_from(
        &self,
        session: SessionId,
        channel: ChannelId,
        join: RequestId,
    ) -> Result<DmCallOutcome, ClientError> {
        let ring = self.call_action(session, CallAction::Ring { channel })?;
        Ok(match ring.await {
            Ok(ActionOutcome::Done | ActionOutcome::Unconfirmed) => DmCallOutcome::Rang,
            Ok(ActionOutcome::NotSent) | Err(_) => DmCallOutcome::NotRung,
            Ok(ActionOutcome::Refused(code)) => DmCallOutcome::Refused {
                code,
                left: code == Some(WsErrorCode::CallRequiresAcceptance)
                    && self.alone_in_voice(session, channel).await
                    && self.voice().leave_joined_by(join),
            },
        })
    }

    /// Waits until the call `join` asked for has its media, secured;
    /// `false` when it will not get any.
    async fn media_connected(&self, join: RequestId) -> bool {
        self.voice().join_answered(join).await;
        let mut status = self.call_status();
        loop {
            match &*status.borrow_and_update() {
                CallStatus::Held { owner, media, .. } if owner.request_id == join => {
                    if media.error.is_some() {
                        return false;
                    }
                    if matches!(media.state, Some(EngineState::Connected { secured: true })) {
                        return true;
                    }
                }
                _ => return false,
            }
            if status.changed().await.is_err() {
                return false;
            }
        }
    }

    async fn alone_in_voice(&self, session: SessionId, channel: ChannelId) -> bool {
        let (reply, rx) = oneshot::channel();
        let asked = self.session(session).is_ok_and(|s| {
            s.command(SessionCommand::AloneIn { channel, reply })
                .is_ok()
        });
        asked && rx.await.unwrap_or(false)
    }

    /// Declines a DM call, acts on somebody in voice, or sets the status
    /// line of the voice channel the user is in (see [`CallAction`]). The
    /// receiver answers once the server applied or refused it; dropping it
    /// gives up a ring that waits for the server's limit.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`] or [`ClientError::Busy`].
    pub fn call_action(
        &self,
        session: SessionId,
        action: CallAction,
    ) -> Result<oneshot::Receiver<ActionOutcome>, ClientError> {
        let (reply, rx) = oneshot::channel();
        self.session(session)?.command(SessionCommand::CallAct {
            request: new_request_id(),
            action,
            reply,
        })?;
        Ok(rx)
    }

    /// Answers the DM call that rings in `channel`: joins it, leaving any
    /// other call. The ring stops once the join is on its way.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::join_voice`]; the call goes on ringing then.
    pub fn answer_dm_call(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<RequestId, ClientError> {
        self.answer((session, channel), false)
    }

    fn answer(
        &self,
        (session, channel): (SessionId, ChannelId),
        camera: bool,
    ) -> Result<RequestId, ClientError> {
        let request = self.join_voice(session, channel)?;
        self.voice().camera_in(session, channel, camera);
        let _ = self.call_action(session, CallAction::Answered { channel });
        Ok(request)
    }

    /// The same, with the user's camera on as soon as they are in the call.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::answer_dm_call`].
    pub fn answer_dm_video_call(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<RequestId, ClientError> {
        self.answer((session, channel), true)
    }
}
