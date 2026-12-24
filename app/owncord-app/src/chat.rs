//! `ChatActions` over `ClientHandle`.

use feat_chat::{
    ChatActions, Dismissal, DmAction, DmDone, GroupCreated, RequestAccepted, SendAnswer,
    SendRejected,
};
use feat_connect::ConnectBackend as _;
use gpui::{App, AppContext as _, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::channel_media::{
    ChannelMedia, ChannelMediaMonths, ChannelMediaPage, MediaError, MediaQuery,
};
use owncord_client::my_uploads::StorageUsage;
use owncord_client::settings::registry;
use owncord_client::types::{
    ActionOutcome, CallAction, ChannelId, ClientMessageId, DmCallOutcome, DmRequestId, JumpLanding,
    KeyChange, MessageAction, MessageId, MessageRow, MessageSticker, PeerVolume, PendingCert,
    PresenceChange, ReplyTo, SavedDraft, SearchFailure, SearchPage, SearchRequest, SecretString,
    SessionId, TrustedKey, UserId, WindowKey, WsErrorCode,
};
use owncord_client::{
    ClientError, ClientHandle, DmError, IdentityError, PeerSound, SavedServer, SendTicket,
    SettingGroup,
};
use owncord_ui::errors::refusal;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{DmCallView, JoinBy, ViewModels, VoiceControl, call_channel};

use crate::connect_backend::ClientConnect;

/// The production chat actions: commands go to the client; Log out goes
/// through the sign-in backend, which owns the saved sign-ins. The view
/// models are where a DM that was opened shows its popup.
#[derive(Clone)]
pub struct ClientChat(
    pub ClientHandle,
    pub ClientConnect,
    pub WeakEntity<ViewModels>,
);

/// The tab of `session`, which ends now, goes at once.
pub(crate) fn leave(models: &WeakEntity<ViewModels>, session: SessionId, cx: &mut App) {
    if let Some(models) = models.upgrade() {
        models.update(cx, |m, cx| m.leave_server(session, cx));
    }
}

/// The user's own mute or deafen, for the held call and every later one.
pub(crate) fn control_voice(client: &ClientHandle, control: VoiceControl) {
    match control {
        VoiceControl::Mute(muted) => client.set_voice_muted(muted),
        VoiceControl::Deafen(deafened) => client.set_voice_deafened(deafened),
    }
}

pub(crate) fn failed(key: Key, cx: &mut App) {
    Toast::new(ToastKind::Error, Text::new(key)).show(cx);
}

/// The one answer for a command that was not queued: the log gets why, and
/// a full queue is said.
fn not_queued(what: &str, error: ClientError, cx: &mut App) {
    tracing::warn!(error = %error, "{what} not queued");
    if error == ClientError::Busy {
        failed(Key::ComposerBusy, cx);
    }
}

/// Reads `thread` alone.
pub(crate) fn read_thread(
    client: &ClientHandle,
    session: SessionId,
    thread: ChannelId,
    cx: &App,
) -> gpui::Task<JumpLanding> {
    match client.load_thread(session, thread) {
        Ok(answer) => cx
            .background_executor()
            .spawn(async move { answer.await.unwrap_or(JumpLanding::Failed) }),
        Err(e) => {
            tracing::warn!(error = %e, "thread not read");
            gpui::Task::ready(JumpLanding::Failed)
        }
    }
}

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
fn action_error(outcome: Option<ActionOutcome>) -> Option<Key> {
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
            crate::call_alerts::needs_acceptance(&models, session, dm, cx);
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
            crate::call_alerts::not_rung(&entity, session, dm, true, cx);
        }
        DmCallOutcome::Refused { code, left } => {
            if newest && !left {
                crate::call_alerts::not_rung(&entity, session, dm, false, cx);
            }
            ring_refused(models, session, dm, code, cx);
        }
        _ => {}
    }
}

/// Where the user is: the server on screen and their call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    session: Option<SessionId>,
    call: Option<(SessionId, ChannelId)>,
}

impl Place {
    fn now(models: &ViewModels, cx: &App) -> Self {
        Self {
            session: models.navigator.read(cx).session(),
            call: call_channel(models.voice.read(cx).status()),
        }
    }

    /// Whether what the user asked for here still holds at `now`: they
    /// neither went to another server nor joined another call.
    fn holds(self, now: Self) -> bool {
        now.session == self.session && (now.call.is_none() || now.call == self.call)
    }
}

impl ClientChat {
    /// Opens or creates the DM with `user` and shows it, unless the user
    /// opened another conversation meanwhile, then hands its channel to
    /// `then`.
    fn open_dm_then(
        &self,
        session: SessionId,
        user: UserId,
        then: impl FnOnce(&Self, ChannelId, &mut App) + 'static,
        cx: &mut App,
    ) {
        // It shows there, also for a person in the call's own window.
        crate::platform::bring_forward(cx);
        let chat = self.clone();
        let client = self.0.clone();
        let models = self.2.clone();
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

/// Runs `read` on tokio over the media calls of a session, if it is there.
/// Dropping the answer ends the read.
fn read_media<T: Send + 'static, F>(
    media: Option<ChannelMedia>,
    read: impl FnOnce(ChannelMedia) -> F,
    cx: &mut App,
) -> gpui::Task<Option<T>>
where
    F: Future<Output = Result<T, MediaError>> + Send + 'static,
{
    let Some(media) = media else {
        return gpui::Task::ready(None);
    };
    let read = spawn_tokio(cx, read(media));
    cx.background_executor().spawn(async move {
        match read.await {
            Ok(Ok(answer)) => Some(answer),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "channel media not read");
                None
            }
            Err(_) => None,
        }
    })
}

/// Turns a queued send into the answer the message box waits for.
fn answer(sent: Result<SendTicket, ClientError>, cx: &mut App) -> Result<SendAnswer, SendRejected> {
    let ticket = sent.map_err(|e| {
        tracing::warn!(error = %e, "message not queued");
        match e {
            ClientError::Busy => SendRejected::Busy,
            _ => SendRejected::NoSession,
        }
    })?;
    Ok(cx.background_executor().spawn(async move {
        match ticket.result.await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "the outbox did not take the message");
                Err(e.into())
            }
            Err(_) => Err(SendRejected::NoSession),
        }
    }))
}

impl ChatActions for ClientChat {
    fn report_message(
        &self,
        overlay: &gpui::Entity<owncord_ui::OverlayHost>,
        session: SessionId,
        row: &MessageRow,
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        crate::moderation::report_message(
            &self.0,
            self.2.clone(),
            overlay,
            session,
            row,
            window,
            cx,
        );
    }

    fn purge_messages(
        &self,
        overlay: &gpui::Entity<owncord_ui::OverlayHost>,
        session: SessionId,
        channel: ChannelId,
        name: gpui::SharedString,
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        let of = feat_moderation::Purged {
            session,
            channel,
            name,
        };
        crate::moderation::purge(&self.0, self.2.clone(), overlay, of, window, cx);
    }

    fn developer_mode(&self) -> bool {
        self.0
            .settings()
            .group(SettingGroup::App)
            .bool(registry::DEVELOPER_MODE)
    }

    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        // The local echo and its fate arrive through the deltas; the ticket
        // only says whether the outbox took the message.
        answer(self.0.send_message(session, channel, text), cx)
    }

    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        answer(self.0.send_reply(session, channel, text, to), cx)
    }

    fn send_sticker(
        &self,
        session: SessionId,
        channel: ChannelId,
        sticker: MessageSticker,
        to: Option<ReplyTo>,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        answer(self.0.send_sticker(session, channel, sticker, to), cx)
    }

    fn retry_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        if let Err(e) = self.0.retry_message(session, id) {
            not_queued("retry", e, cx);
        }
    }

    fn discard_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        if let Err(e) = self.0.discard_message(session, id) {
            not_queued("delete of a failed message", e, cx);
        }
    }

    fn keep_draft(&self, session: SessionId, channel: ChannelId, draft: SavedDraft, _: &mut App) {
        // A session that ended keeps what it last had.
        if let Err(e) = self.0.keep_draft(session, channel, draft) {
            tracing::debug!(error = %e, "draft not kept");
        }
    }

    fn typing(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        if let Err(e) = self.0.typing(session, channel) {
            tracing::debug!(error = %e, "typing not sent");
        }
    }

    fn read_requests(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.0.read_requests(session) {
            tracing::debug!(error = %e, "message requests not read");
        }
    }

    fn mark_read(&self, session: SessionId, channels: Vec<ChannelId>, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        if let Err(e) = self.0.mark_read(session, channels) {
            not_queued("mark as read", e, cx);
        }
    }

    fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::idle::note_activity(&self.0, cx);
        match self.0.message_action(session, channel, message, action) {
            Ok(rx) => cx.background_spawn(async move { rx.await.ok() }),
            Err(e) => {
                tracing::warn!(error = %e, "message action not sent");
                gpui::Task::ready(Some(owncord_client::types::ActionOutcome::NotSent))
            }
        }
    }

    fn load_threads(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: owncord_client::types::ThreadQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ThreadPage>> {
        let rx = match self.0.load_threads(session, channel, query) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "threads not read");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(page)) => Some(page),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "threads not read");
                    None
                }
                Err(_) => None,
            }
        })
    }

    fn load_media(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaPage>> {
        let read = |m: ChannelMedia| async move { m.page(channel, &query).await };
        read_media(self.0.channel_media(session), read, cx)
    }

    fn load_media_months(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaMonths>> {
        let read = |m: ChannelMedia| async move { m.months(channel, &query).await };
        read_media(self.0.channel_media(session), read, cx)
    }

    fn load_storage(&self, session: SessionId, cx: &mut App) -> gpui::Task<Option<StorageUsage>> {
        let read = |m: ChannelMedia| async move { m.usage().await };
        read_media(self.0.channel_media(session), read, cx)
    }

    fn load_pins(
        &self,
        session: SessionId,
        channel: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        let rx = match self.0.load_pins(session, channel) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "pins not read");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(rows)) => Some(rows),
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "pins not read");
                    None
                }
                Err(_) => None,
            }
        })
    }

    fn load_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        cx: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        let rx = match self.0.load_message(session, channel, message) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "message not read");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(row)) => row,
                Ok(Err(e)) => {
                    tracing::warn!(error = %e, "message not read");
                    None
                }
                Err(_) => None,
            }
        })
    }

    fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        read_thread(&self.0, session, thread, cx)
    }

    fn thread_action(
        &self,
        session: SessionId,
        action: owncord_client::types::ThreadAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::idle::note_activity(&self.0, cx);
        let rx = match self.0.thread_action(session, action) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "thread action not sent");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move { rx.await.ok() })
    }

    fn invites(
        &self,
        session: SessionId,
        call: owncord_client::invites::InviteCall,
        cx: &mut App,
    ) -> gpui::Task<
        Result<Vec<owncord_client::invites::Invite>, owncord_client::moderation::ModerationError>,
    > {
        use owncord_client::moderation::ModerationError;
        crate::idle::note_activity(&self.0, cx);
        let Some(invites) = self.0.invites(session) else {
            return gpui::Task::ready(Err(ModerationError::Failed));
        };
        let answer = spawn_tokio(cx, async move { invites.run(call).await });
        cx.background_executor().spawn(async move {
            let result = answer.await.unwrap_or(Err(ModerationError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "invites");
            }
            result
        })
    }

    fn poll_action(
        &self,
        session: SessionId,
        action: owncord_client::types::PollAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::idle::note_activity(&self.0, cx);
        let rx = match self.0.poll_action(session, action) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "poll action not sent");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move { rx.await.ok() })
    }

    fn forward(
        &self,
        session: SessionId,
        action: owncord_client::types::ForwardAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::idle::note_activity(&self.0, cx);
        let rx = match self.0.forward(session, action) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "forward not sent");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move { rx.await.ok() })
    }

    fn new_message_id(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
        let Ok(rx) = self.0.new_message_id(session) else {
            return gpui::Task::ready(None);
        };
        cx.background_executor()
            .spawn(async move { rx.await.ok().flatten() })
    }

    fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::idle::note_activity(&self.0, cx);
        let rx = match self.0.set_sidebar_pin(session, channel, pinned) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "sidebar pin not sent");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move { rx.await.ok() })
    }

    fn set_age_consent(
        &self,
        session: SessionId,
        channel: ChannelId,
        agreed: bool,
        cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        let answer = spawn_tokio(cx, async move {
            client.set_age_consent(session, channel, agreed).await
        });
        cx.background_executor().spawn(async move {
            let result = answer
                .await
                .unwrap_or(Err(owncord_client::ChannelError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, agreed, "age consent not saved");
            }
            result
        })
    }

    fn manage_channels(
        &self,
        session: SessionId,
        op: owncord_client::types::ChannelOp,
        cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        let answer = spawn_tokio(cx, async move { client.manage_channels(session, op).await });
        cx.background_executor().spawn(async move {
            let result = answer
                .await
                .unwrap_or(Err(owncord_client::ChannelError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "the channels were not changed");
            }
            result
        })
    }

    fn load_reaction_users(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: owncord_client::types::MessageId,
        emoji: &str,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        let rx = match self.0.load_reaction_users(session, channel, message, emoji) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::debug!(error = %e, "reaction users not read");
                return gpui::Task::ready(None);
            }
        };
        cx.background_executor().spawn(async move {
            match rx.await {
                Ok(Ok(users)) => Some(users),
                Ok(Err(e)) => {
                    tracing::debug!(error = %e, "reaction users not read");
                    None
                }
                Err(_) => None,
            }
        })
    }

    fn trusted_keys(&self, session: SessionId, user: UserId, _cx: &App) -> Option<Vec<TrustedKey>> {
        self.0.trusted_keys(session, user)
    }

    fn confirm_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
        cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        let saved = self.0.confirm_peer_key(session, user, key);
        cx.background_executor().spawn(saved)
    }

    fn forget_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
        cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        let saved = self.0.forget_peer_key(session, user, key);
        cx.background_executor().spawn(saved)
    }

    fn load_older(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.load_older(session, window) {
            tracing::debug!(error = %e, "older page not asked for");
        }
    }

    fn load_newer(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.load_newer(session, window) {
            tracing::debug!(error = %e, "newer page not asked for");
        }
    }

    fn retry_now(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.0.retry_now(session) {
            tracing::debug!(error = %e, "retry not asked for");
        }
    }

    fn release_history(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.release_history(session, window) {
            tracing::debug!(error = %e, "history not released");
        }
    }

    fn jump_to_present(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.0.jump_to_present(session, window) {
            tracing::debug!(error = %e, "present not asked for");
        }
    }

    fn mark_seen(&self, session: SessionId, channel: ChannelId, message: MessageId, _cx: &mut App) {
        if let Err(e) = self.0.mark_seen(session, channel, message) {
            tracing::debug!(error = %e, "read mark not sent");
        }
    }

    fn join_voice(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self.0.join_voice(session, channel) {
            self.join_not_sent(e, (session, channel), JoinBy::Channel, cx);
        }
    }

    fn keep_identity_key(&self, cx: &mut App) {
        self.keep_key_and_join(cx);
    }

    fn answer_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self.0.answer_dm_call(session, channel) {
            self.join_not_sent(e, (session, channel), JoinBy::Answer, cx);
        }
    }

    fn join_voice_with_password(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: SecretString,
        _cx: &mut App,
    ) -> bool {
        self.0
            .join_voice_with_password(session, channel, password)
            .inspect_err(|e| tracing::warn!(error = %e, "voice join not sent"))
            .is_ok()
    }

    fn cancel_voice_join(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        self.0.cancel_voice_join(session, channel);
    }

    fn peer_sound(&self, session: SessionId, user: UserId, _cx: &App) -> PeerSound {
        self.0.peer_sound(session, user)
    }

    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, _cx: &mut App) {
        let volume = PeerVolume::new(percent);
        if let Err(e) = self.0.set_peer_volume(session, user, volume) {
            tracing::debug!(error = %e, "volume not set");
        }
    }

    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, _cx: &mut App) {
        if let Err(e) = self.0.set_peer_muted(session, user, muted) {
            tracing::debug!(error = %e, "mute not set");
        }
    }

    fn decline_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = (self.0).call_action(session, CallAction::Decline { channel }) {
            not_queued("call decline", e, cx);
        }
    }

    fn start_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        let client = self.0.clone();
        let call = spawn_tokio(
            cx,
            async move { client.start_dm_call(session, channel).await },
        );
        let (this, models) = (self.clone(), self.2.clone());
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
                    this.join_not_sent(e, (session, channel), JoinBy::Ring, cx);
                }
            });
        })
        .detach();
    }

    fn ring_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        let client = self.0.clone();
        let ring = spawn_tokio(
            cx,
            async move { client.ring_dm_call(session, channel).await },
        );
        let models = self.2.clone();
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

    fn voice_action(&self, session: SessionId, action: CallAction, cx: &mut App) {
        let answer = match self.0.call_action(session, action) {
            Ok(answer) => answer,
            Err(e) => {
                tracing::warn!(error = %e, "voice action not sent");
                failed(Key::VoiceActionFailed, cx);
                return;
            }
        };
        cx.spawn(async move |cx| {
            let outcome = answer.await;
            tracing::debug!(?outcome, "voice action answered");
            if let Some(key) = action_error(outcome.ok()) {
                cx.update(|cx| failed(key, cx));
            }
        })
        .detach();
    }

    fn leave_voice(&self, session: SessionId, _cx: &mut App) {
        self.0.leave_voice(session);
    }

    fn set_voice_control(&self, control: VoiceControl, _cx: &mut App) {
        control_voice(&self.0, control);
    }

    fn search(
        &self,
        session: SessionId,
        request: SearchRequest,
        cx: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        // The request reads over the transport, which needs tokio's reactor.
        match self.0.search(session, request) {
            Ok(reply) => {
                let task = spawn_tokio(cx, reply);
                cx.background_executor()
                    .spawn(async move { task.await.unwrap_or(Err(SearchFailure::Network)) })
            }
            Err(e) => {
                tracing::debug!(error = %e, "search not started");
                gpui::Task::ready(Err(SearchFailure::Network))
            }
        }
    }

    fn jump_to_message(
        &self,
        session: SessionId,
        window: WindowKey,
        message: MessageId,
        cx: &mut App,
    ) {
        if let Err(e) = self.0.jump_to_message(session, window, message) {
            tracing::debug!(error = %e, "jump not asked for");
            let why = Text::new(Key::JumpFailed);
            Toast::new(ToastKind::Error, why).show(cx);
        }
    }

    fn set_presence(&self, session: SessionId, change: PresenceChange, cx: &mut App) {
        if let Err(e) = self.0.set_presence(session, change) {
            not_queued("status change", e, cx);
        }
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        if self.1.log_out(session, cx) {
            leave(&self.2, session, cx);
        }
    }

    fn saved_servers(&self) -> Vec<SavedServer> {
        self.1.saved_servers()
    }

    fn mark_server_read(&self, session: SessionId, cx: &mut App) {
        if let Err(e) = self.0.mark_server_read(session) {
            not_queued("mark server as read", e, cx);
        }
    }

    fn close_server(&self, session: SessionId, cx: &mut App) {
        if self.1.close_server(session, cx) {
            leave(&self.2, session, cx);
        }
    }

    fn remove_server(&self, session: SessionId, cx: &mut App) {
        if self.1.remove_server(session, cx) {
            leave(&self.2, session, cx);
        }
    }

    fn trust_certificate(&self, session: SessionId, pending: PendingCert, cx: &mut App) {
        self.1.trust_for_session(session, pending, cx);
    }

    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App) {
        self.open_dm_then(session, user, |_, _, _| {}, cx);
    }

    fn call_person(&self, session: SessionId, user: UserId, cx: &mut App) {
        let asked_at = (self.2.upgrade()).map(|m| Place::now(m.read(cx), cx));
        let call = move |chat: &Self, channel, cx: &mut App| {
            let Some(models) = chat.2.upgrade() else {
                return;
            };
            // Opening the DM took a while: no call out of the blue.
            let now = Place::now(models.read(cx), cx);
            if !asked_at.is_some_and(|p| p.session == Some(session) && p.holds(now)) {
                return;
            }
            match models.read(cx).dm_call(session, channel, cx) {
                DmCallView::None => chat.start_call(session, channel, cx),
                DmCallView::Incoming(_) | DmCallView::Live { .. } => {
                    chat.answer_call(session, channel, cx);
                }
                _ => {}
            }
        };
        self.open_dm_then(session, user, call, cx);
    }

    fn dm_action(&self, session: SessionId, action: DmAction, done: DmDone, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        cx.spawn(async move |cx| {
            let task = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    match action {
                        DmAction::Rename { channel, name } => {
                            client.rename_group_dm(session, channel, name).await
                        }
                        DmAction::AddMembers { channel, users } => {
                            client.add_group_members(session, channel, users).await
                        }
                        DmAction::RemoveMember { channel, user } => {
                            client.remove_group_member(session, channel, user).await
                        }
                        DmAction::TransferOwner { channel, user } => {
                            client.transfer_group_owner(session, channel, user).await
                        }
                        DmAction::Close { channel } => client.close_dm(session, channel).await,
                    }
                })
            });
            // A runtime that is gone cancelled the call: the dialog that
            // asked shows its generic failure.
            let result = task.await.unwrap_or(Err(DmError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "direct message change refused");
            }
            cx.update(|cx| done(result, cx));
        })
        .detach();
    }

    fn create_group_dm(
        &self,
        session: SessionId,
        recipients: Vec<UserId>,
        name: String,
        done: GroupCreated,
        cx: &mut App,
    ) {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        cx.spawn(async move |cx| {
            let task = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    client.create_group_dm(session, recipients, name).await
                })
            });
            // A runtime that is gone cancelled the call: the picker that
            // asked shows its generic failure. The group is shown by the
            // picker, which knows whether the viewer is still on `session`.
            let result = task.await.unwrap_or(Err(DmError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "group direct message not created");
            }
            cx.update(|cx| done(result, cx));
        })
        .detach();
    }

    fn accept_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        done: RequestAccepted,
        cx: &mut App,
    ) {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        cx.spawn(async move |cx| {
            let task = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    client.accept_dm_request(session, request).await
                })
            });
            // A runtime that is gone cancelled the call: the row shows its
            // generic failure. The DM is shown by the Direct panel, which
            // knows whether the viewer is still on `session`.
            let result = task.await.unwrap_or(Err(DmError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "message request not accepted");
            }
            cx.update(|cx| done(result, cx));
        })
        .detach();
    }

    fn dismiss_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        how: Dismissal,
        done: DmDone,
        cx: &mut App,
    ) {
        crate::idle::note_activity(&self.0, cx);
        let client = self.0.clone();
        cx.spawn(async move |cx| {
            let task = cx.update(|cx| {
                spawn_tokio(cx, async move {
                    match how {
                        Dismissal::Ignore => client.ignore_dm_request(session, request).await,
                        Dismissal::Delete => client.delete_dm_request(session, request).await,
                        Dismissal::Block => client.block_dm_request(session, request).await,
                    }
                })
            });
            let result = task.await.unwrap_or(Err(DmError::Failed));
            if let Err(e) = &result {
                tracing::warn!(error = %e, "message request not decided");
            }
            cx.update(|cx| done(result, cx));
        })
        .detach();
    }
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
