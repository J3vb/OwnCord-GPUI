//! Ringing in a direct message: the calls that start there, what becomes of
//! each ring, and why one was refused.

use feat_chat::ChatActions as _;
use gpui::{App, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::types::{
    ActionOutcome, ChannelId, DmCallOutcome, SessionId, UserId, WsErrorCode,
};
use owncord_client::{ClientError, DmError, IdentityError};
use owncord_ui::errors::refusal;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{DmCallView, JoinBy, ViewModels};

use crate::actions::chat::{ClientChat, failed};

/// What to say about a join that was not sent.
pub(crate) fn join_error(error: &ClientError) -> Key {
    match error {
        ClientError::VoiceKey(IdentityError::Keychain) => Key::VoiceIdentityUnavailable,
        ClientError::VoiceKey(IdentityError::Unreadable) => Key::VoiceIdentityDamaged,
        _ => Key::VoiceJoinRefused,
    }
}

/// What to say about a refused moderator's action or status line; `None`
/// when it went through, or may have.
pub(crate) fn action_error(outcome: Option<ActionOutcome>) -> Option<Key> {
    match outcome {
        Some(ActionOutcome::Done | ActionOutcome::Unconfirmed) => None,
        Some(ActionOutcome::Refused(code)) => Some(refusal(
            code,
            &[
                (WsErrorCode::Forbidden, Key::VoiceActionForbidden),
                (WsErrorCode::ChannelFull, Key::VoiceChannelFull),
            ],
            Key::VoiceActionFailed,
        )),
        Some(ActionOutcome::NotSent) | None => Some(Key::VoiceActionFailed),
    }
}

/// Says why the server did not ring in `dm`.
fn ring_refused(
    models: &WeakEntity<ViewModels>,
    session: SessionId,
    dm: ChannelId,
    code: Option<WsErrorCode>,
    cx: &mut App,
) {
    if code == Some(WsErrorCode::CallRequiresAcceptance) {
        if let Some(models) = models.upgrade() {
            crate::voice::dm_alerts::needs_acceptance(&models, session, dm, cx);
        }
    } else if let Some(key) = action_error(Some(ActionOutcome::Refused(code))) {
        failed(key, cx);
    }
}

/// Counts a try to ring.
fn try_ring(models: &WeakEntity<ViewModels>, cx: &mut App) -> u64 {
    let Some(models) = models.upgrade() else {
        return 0;
    };
    let calls = models.read(cx).calls.clone();
    calls.update(cx, |c, cx| {
        cx.notify();
        c.try_ring()
    })
}

/// Says what became of the ring of the try `number`, unless it went out.
pub fn rang(
    models: &WeakEntity<ViewModels>,
    (session, dm): (SessionId, ChannelId),
    number: u64,
    outcome: DmCallOutcome,
    cx: &mut App,
) {
    tracing::debug!(?outcome, "DM call rung");
    let Some(entity) = models.upgrade() else {
        return;
    };
    let calls = entity.read(cx).calls.clone();
    if outcome == DmCallOutcome::AlreadyCalling {
        calls.update(cx, |c, _| c.take_back(number));
        return;
    }
    let newest = calls.update(cx, |c, _| c.end_try(number));
    match outcome {
        // Not joined, and in that call all the same: it was lost and joined
        // again before it could ring.
        DmCallOutcome::NotRung | DmCallOutcome::NotJoined if newest => {
            crate::voice::dm_alerts::not_rung(&entity, session, dm, true, cx);
        }
        DmCallOutcome::Refused { code, left } => {
            if newest && !left {
                crate::voice::dm_alerts::not_rung(&entity, session, dm, false, cx);
            }
            ring_refused(models, session, dm, code, cx);
        }
        _ => {}
    }
}

/// Where the user is: the server on screen and their call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    session: Option<SessionId>,
    call: Option<(SessionId, ChannelId)>,
}

impl Place {
    pub(crate) fn now(models: &ViewModels, cx: &App) -> Self {
        Self {
            session: models.navigator.read(cx).session(),
            call: models.voice.read(cx).place(),
        }
    }

    /// Whether what the user asked for here still holds at `now`: they
    /// neither went to another server nor joined another call.
    pub(crate) fn holds(self, now: Self) -> bool {
        now.session == self.session && (now.call.is_none() || now.call == self.call)
    }
}

impl ClientChat {
    /// Opens or creates the DM with `user` and shows it, unless the user
    /// opened another conversation meanwhile, then hands its channel to
    /// `then`.
    pub(super) fn open_dm_then(
        &self,
        session: SessionId,
        user: UserId,
        then: impl FnOnce(&Self, ChannelId, &mut App) + 'static,
        cx: &mut App,
    ) {
        // It shows there, also for a person in the call's own window.
        crate::window::main::bring_forward(cx);
        let chat = self.clone();
        let client = self.client.clone();
        let models = self.models.clone();
        let asked_at = models
            .upgrade()
            .map(|m| m.read(cx).navigator.read(cx).on_screen());
        cx.spawn(async move |cx| {
            let task =
                cx.update(|cx| spawn_tokio(cx, async move { client.open_dm(session, user).await }));
            let channel = match task.await {
                Ok(Ok(channel)) => channel,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "direct message not opened");
                    let failed = match e {
                        DmError::RateLimited => Key::ErrorRateLimited,
                        DmError::Refused => Key::DmRefused,
                        DmError::NewMember => Key::ErrorNewMember,
                        DmError::TimedOut => Key::ErrorTimedOut,
                        _ => Key::DmCreateFailed,
                    };
                    cx.update(|cx| {
                        let here = models.upgrade().is_some_and(|m| {
                            m.read(cx).navigator.read(cx).session() == Some(session)
                        });
                        if here {
                            Toast::new(ToastKind::Error, Text::new(failed)).show(cx);
                        }
                    });
                    return;
                }
                Err(_) => return,
            };
            // The session's DM list holds the DM by now (G-400): show it,
            // unless the user moved to another server meanwhile.
            models
                .update(cx, |m, cx| {
                    m.navigator.update(cx, |n, cx| {
                        let here = n.session() == Some(session);
                        if here && asked_at.is_some_and(|at| n.show_asked_dm(channel, at)) {
                            cx.notify();
                        }
                    });
                })
                .ok();
            cx.update(|cx| then(&chat, channel, cx));
        })
        .detach();
    }
}

/// Calls in the DM `channel`, with `video` with the camera on: joins it and
/// rings there.
pub(super) fn start_call(
    chat: &ClientChat,
    (session, channel): (SessionId, ChannelId),
    video: bool,
    cx: &mut App,
) {
    let client = chat.client.clone();
    let call = spawn_tokio(cx, async move {
        if video {
            client.start_dm_video_call(session, channel).await
        } else {
            client.start_dm_call(session, channel).await
        }
    });
    let by = if video {
        JoinBy::VideoRing
    } else {
        JoinBy::Ring
    };
    let (this, models) = (chat.clone(), chat.models.clone());
    let number = try_ring(&models, cx);
    cx.spawn(async move |cx| {
        let (outcome, error) = match call.await {
            Ok(Ok(outcome)) => (outcome, None),
            Ok(Err(e)) => (DmCallOutcome::NotJoined, Some(e)),
            Err(_) => return,
        };
        cx.update(|cx| {
            rang(&models, (session, channel), number, outcome, cx);
            if let Some(e) = error {
                this.join_not_sent(e, (session, channel), by, cx);
            }
        });
    })
    .detach();
}

/// Rings in the DM `channel` again.
pub(super) fn ring_call(chat: &ClientChat, session: SessionId, channel: ChannelId, cx: &mut App) {
    let client = chat.client.clone();
    let ring = spawn_tokio(
        cx,
        async move { client.ring_dm_call(session, channel).await },
    );
    let models = chat.models.clone();
    let number = try_ring(&models, cx);
    // Waiting also keeps a ring that is held back for the server's limit.
    cx.spawn(async move |cx| {
        let outcome = match ring.await {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "ring not sent");
                DmCallOutcome::NotRung
            }
            Err(_) => return,
        };
        cx.update(|cx| rang(&models, (session, channel), number, outcome, cx));
    })
    .detach();
}

/// Opens the DM with `user` and calls there, or takes the call that is up.
pub(super) fn call_person(chat: &ClientChat, session: SessionId, user: UserId, cx: &mut App) {
    let asked_at = (chat.models.upgrade()).map(|m| Place::now(m.read(cx), cx));
    let call = move |chat: &ClientChat, channel, cx: &mut App| {
        let Some(models) = chat.models.upgrade() else {
            return;
        };
        // Opening the DM took a while: no call out of the blue.
        let now = Place::now(models.read(cx), cx);
        if !asked_at.is_some_and(|p| p.session == Some(session) && p.holds(now)) {
            return;
        }
        match models.read(cx).dm_call(session, channel, cx) {
            DmCallView::None => start_call(chat, (session, channel), false, cx),
            DmCallView::Incoming(_) | DmCallView::Live { .. } => {
                chat.answer_call(session, channel, cx);
            }
            _ => {}
        }
    };
    chat.open_dm_then(session, user, call, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Edge case: while the DM of "Call" opens, the user goes to another
    /// server or joins another call.
    #[test]
    fn a_call_asked_for_elsewhere_is_not_started() {
        let session = |n| SessionId::new(n);
        let call = |s, c| session(s).zip(ChannelId::new(c));
        let at = |s, call| Place {
            session: session(s),
            call,
        };
        let asked = at(1, call(1, 7));
        assert!(asked.holds(asked));
        assert!(asked.holds(at(1, None)), "that call ended");
        assert!(!asked.holds(at(2, call(1, 7))));
        assert!(!asked.holds(at(1, call(1, 8))));
        assert!(!asked.holds(at(1, call(2, 7))));
        assert!(!at(1, None).holds(asked));
    }
}
