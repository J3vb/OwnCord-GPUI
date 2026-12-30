//! A join whose session has no place for the user's key yet (UI-185, D-516):
//! looks for one, asks the user, and joins.

use gpui::App;
use owncord_bridge::spawn_tokio;
use owncord_client::ClientError;
use owncord_client::types::{ChannelId, SessionId};
use owncord_viewmodel::{DmCallView, JoinBy, VoiceCall};

use crate::actions::chat::ring::Place;
use crate::actions::chat::{ClientChat, failed, join_error};
use feat_chat::ChatActions as _;

impl ClientChat {
    /// The join of `channel` was not sent: gets the key it lacks and joins,
    /// or says why there is no call.
    pub(crate) fn join_not_sent(
        &self,
        error: ClientError,
        (session, channel): (SessionId, ChannelId),
        by: JoinBy,
        cx: &mut App,
    ) {
        tracing::warn!(error = %error, "voice join not sent");
        if error != ClientError::VoiceNotReady || !self.client.lacks_identity_key(session) {
            failed(join_error(&error), cx);
            return;
        }
        // A keyring may have opened since the sign-in, and the user may have
        // chosen the files on another server.
        let found = spawn_tokio(cx, self.connect.sign_ins.identity_key(session));
        let this = self.clone();
        let asked_at = self.place(cx);
        cx.spawn(async move |cx| {
            let Ok(found) = found.await else { return };
            cx.update(|cx| match found {
                // A keyring may ask for its password: no call out of the
                // blue once the user is elsewhere.
                Ok(())
                    if !asked_at
                        .zip(this.place(cx))
                        .is_some_and(|(at, now)| at.holds(now)) => {}
                Ok(()) => this.join_by((session, channel), by, cx),
                // The session ended meanwhile.
                Err(_) if !this.client.has_session(session) => {}
                Err(ClientError::VoiceNotReady) => {
                    this.with_voice(cx, |v| v.ask_identity(session, channel, by));
                }
                Err(e) => failed(join_error(&e), cx),
            });
        })
        .detach();
    }

    /// Keeps the user's key in a file, as they chose, and goes on with the
    /// join that waits for it.
    pub(crate) fn keep_key_and_join(&self, cx: &mut App) {
        let Some(session) = self
            .with_voice(cx, VoiceCall::identity_chosen)
            .flatten()
            .map(|ask| ask.session)
        else {
            return;
        };
        let sign_ins = self.connect.sign_ins.clone();
        let kept = spawn_tokio(cx, async move {
            sign_ins.keep_in_files().await;
            sign_ins.identity_key(session).await
        });
        let this = self.clone();
        cx.spawn(async move |cx| {
            let kept = kept.await.unwrap_or(Err(ClientError::NoRuntime));
            if let Err(e) = &kept {
                tracing::warn!(error = %e, "the voice key was not kept");
            }
            cx.update(|cx| {
                let next = this.with_voice(cx, |v| v.identity_answered(session, kept.is_ok()));
                if let Some(ask) = next.flatten() {
                    this.join_by((ask.session, ask.channel), ask.by, cx);
                }
            });
        })
        .detach();
    }

    fn place(&self, cx: &App) -> Option<Place> {
        let models = self.models.upgrade()?;
        Some(Place::now(models.read(cx), cx))
    }

    /// Joins `by` what the user pressed; a call to answer that is over by now
    /// is not joined.
    fn join_by(&self, (session, channel): (SessionId, ChannelId), by: JoinBy, cx: &mut App) {
        let answers = matches!(by, JoinBy::Answer | JoinBy::VideoAnswer);
        let call = (self.models.upgrade()).map(|m| m.read(cx).dm_call(session, channel, cx));
        if answers && matches!(call, None | Some(DmCallView::None)) {
            return;
        }
        match by {
            JoinBy::Channel => self.join_voice(session, channel, cx),
            JoinBy::Answer => self.answer_call(session, channel, cx),
            JoinBy::VideoAnswer => self.answer_call_with_video(session, channel, cx),
            JoinBy::Ring => self.start_call(session, channel, cx),
            JoinBy::VideoRing => self.start_video_call(session, channel, cx),
        }
    }

    /// Changes the call's view model, unless the app is closing.
    fn with_voice<T>(&self, cx: &mut App, change: impl FnOnce(&mut VoiceCall) -> T) -> Option<T> {
        let voice = self.models.upgrade()?.read(cx).voice.clone();
        Some(voice.update(cx, |v, cx| {
            cx.notify();
            change(v)
        }))
    }
}
