//! `ChatActions` over `ClientHandle`.

pub(crate) mod ring;

use std::fmt::Display;

use feat_chat::{
    ChatActions, Dismissal, DmAction, DmDone, GroupCreated, RequestAccepted, SendAnswer,
    SendRejected,
};
use feat_connect::ConnectBackend as _;
use gpui::{App, AppContext as _, WeakEntity};
use owncord_bridge::{ask, spawn_tokio};
use owncord_client::channel_media::{
    ChannelMedia, ChannelMediaMonths, ChannelMediaPage, MediaQuery,
};
use owncord_client::my_uploads::{MyUploads, StorageUsage, UploadsApi as _};
use owncord_client::settings::registry;
use owncord_client::types::{
    CallAction, ChannelId, ClientMessageId, DmRequestId, JumpLanding, KeyChange, MessageAction,
    MessageId, MessageRow, MessageSticker, PeerVolume, PendingCert, PresenceChange, ReplyTo,
    SavedDraft, SearchFailure, SearchPage, SearchRequest, SecretString, SessionId, TrustedKey,
    UserId, WindowKey,
};
use owncord_client::{
    ClientError, ClientHandle, DmError, PeerSound, SavedServer, SendTicket, SettingGroup,
};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{JoinBy, ViewModels, VoiceControl};
use tokio::sync::oneshot;
use tracing::Level;

use crate::actions::chat::ring::action_error;
use crate::actions::connect::ClientConnect;

pub(crate) use ring::join_error;
pub use ring::rang;

/// The production chat actions: commands go to the client; Log out goes
/// through the sign-in backend, which owns the saved sign-ins. The view
/// models are where a DM that was opened shows its popup.
#[derive(Clone)]
pub struct ClientChat {
    /// Where the actions go.
    pub client: ClientHandle,
    /// Signs in and out.
    pub connect: ClientConnect,
    /// What the screens show.
    pub models: WeakEntity<ViewModels>,
}

/// The tab of `session`, which ends now, goes at once.
pub(crate) fn leave(models: &WeakEntity<ViewModels>, session: SessionId, cx: &mut App) {
    if let Some(models) = models.upgrade() {
        models.update(cx, |m, cx| m.leave_server(session, cx));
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

/// The answer to a command the client queued; `None` when it was not, which
/// the log gets, or when the session ended first.
fn queued<T: Send + 'static>(
    what: &'static str,
    sent: Result<oneshot::Receiver<T>, ClientError>,
    cx: &App,
) -> gpui::Task<Option<T>> {
    match sent {
        Ok(rx) => cx.background_spawn(async move { rx.await.ok() }),
        Err(e) => {
            tracing::warn!(error = %e, "{what} not sent");
            gpui::Task::ready(None)
        }
    }
}

/// What the client read for `asked`; `None` when it did not, which the log
/// gets at `level`, or when the session ended first.
fn read_back<T: Send + 'static, E: Display + Send + 'static>(
    what: &'static str,
    level: Level,
    asked: Result<oneshot::Receiver<Result<T, E>>, ClientError>,
    cx: &App,
) -> gpui::Task<Option<T>> {
    match asked {
        Ok(rx) => cx.background_spawn(async move {
            (rx.await.ok()?)
                .inspect_err(|e| not_read(what, level, e))
                .ok()
        }),
        Err(e) => {
            not_read(what, level, &e);
            gpui::Task::ready(None)
        }
    }
}

fn not_read(what: &str, level: Level, error: &dyn Display) {
    // A log line's level is fixed where it is written.
    if level == Level::DEBUG {
        tracing::debug!(error = %error, "{what} not read");
    } else {
        tracing::warn!(error = %error, "{what} not read");
    }
}

/// Runs `read` on tokio over the calls about files of a session, if it is
/// there.
/// Dropping the answer ends the read.
fn read_media<M, T: Send + 'static, E, F>(
    media: Option<M>,
    read: impl FnOnce(M) -> F,
    cx: &mut App,
) -> gpui::Task<Option<T>>
where
    E: std::error::Error + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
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
        crate::actions::moderation::report_message(
            &self.client,
            self.models.clone(),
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
        crate::actions::moderation::purge(
            &self.client,
            self.models.clone(),
            overlay,
            of,
            window,
            cx,
        );
    }

    fn developer_mode(&self) -> bool {
        self.client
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
        crate::desktop::idle::note_activity(&self.client, cx);
        // The local echo and its fate arrive through the deltas; the ticket
        // only says whether the outbox took the message.
        answer(self.client.send_message(session, channel, text), cx)
    }

    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        crate::desktop::idle::note_activity(&self.client, cx);
        answer(self.client.send_reply(session, channel, text, to), cx)
    }

    fn send_sticker(
        &self,
        session: SessionId,
        channel: ChannelId,
        sticker: MessageSticker,
        to: Option<ReplyTo>,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        crate::desktop::idle::note_activity(&self.client, cx);
        answer(self.client.send_sticker(session, channel, sticker, to), cx)
    }

    fn retry_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::desktop::idle::note_activity(&self.client, cx);
        if let Err(e) = self.client.retry_message(session, id) {
            not_queued("retry", e, cx);
        }
    }

    fn discard_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::desktop::idle::note_activity(&self.client, cx);
        if let Err(e) = self.client.discard_message(session, id) {
            not_queued("delete of a failed message", e, cx);
        }
    }

    fn keep_draft(&self, session: SessionId, channel: ChannelId, draft: SavedDraft, _: &mut App) {
        // A session that ended keeps what it last had.
        if let Err(e) = self.client.keep_draft(session, channel, draft) {
            tracing::debug!(error = %e, "draft not kept");
        }
    }

    fn typing(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        if let Err(e) = self.client.typing(session, channel) {
            tracing::debug!(error = %e, "typing not sent");
        }
    }

    fn read_requests(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.client.read_requests(session) {
            tracing::debug!(error = %e, "message requests not read");
        }
    }

    fn mark_read(&self, session: SessionId, channels: Vec<ChannelId>, cx: &mut App) {
        crate::desktop::idle::note_activity(&self.client, cx);
        if let Err(e) = self.client.mark_read(session, channels) {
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
        crate::desktop::idle::note_activity(&self.client, cx);
        match self
            .client
            .message_action(session, channel, message, action)
        {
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
        let asked = self.client.load_threads(session, channel, query);
        read_back("threads", Level::WARN, asked, cx)
    }

    fn load_media(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaPage>> {
        let read = |m: ChannelMedia| async move { m.page(channel, &query).await };
        read_media(self.client.channel_media(session), read, cx)
    }

    fn load_media_months(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaMonths>> {
        let read = |m: ChannelMedia| async move { m.months(channel, &query).await };
        read_media(self.client.channel_media(session), read, cx)
    }

    fn load_storage(&self, session: SessionId, cx: &mut App) -> gpui::Task<Option<StorageUsage>> {
        let read = |files: MyUploads| async move { files.usage().await };
        read_media(self.client.my_uploads(session), read, cx)
    }

    fn load_pins(
        &self,
        session: SessionId,
        channel: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        let asked = self.client.load_pins(session, channel);
        read_back("pins", Level::WARN, asked, cx)
    }

    fn load_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        cx: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        let asked = self.client.load_message(session, channel, message);
        let row = read_back("message", Level::WARN, asked, cx);
        cx.background_spawn(async move { row.await.flatten() })
    }

    fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        read_thread(&self.client, session, thread, cx)
    }

    fn thread_action(
        &self,
        session: SessionId,
        action: owncord_client::types::ThreadAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::desktop::idle::note_activity(&self.client, cx);
        queued(
            "thread action",
            self.client.thread_action(session, action),
            cx,
        )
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
        crate::desktop::idle::note_activity(&self.client, cx);
        let Some(invites) = self.client.invites(session) else {
            return gpui::Task::ready(Err(ModerationError::Failed));
        };
        let answer = ask(cx, ModerationError::Failed, async move {
            invites.run(call).await
        });
        cx.background_executor().spawn(async move {
            (answer.await).inspect_err(|e| tracing::warn!(error = %e, "invites"))
        })
    }

    fn poll_action(
        &self,
        session: SessionId,
        action: owncord_client::types::PollAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::desktop::idle::note_activity(&self.client, cx);
        queued("poll action", self.client.poll_action(session, action), cx)
    }

    fn forward(
        &self,
        session: SessionId,
        action: owncord_client::types::ForwardAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        crate::desktop::idle::note_activity(&self.client, cx);
        queued("forward", self.client.forward(session, action), cx)
    }

    fn new_message_id(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
        let Ok(rx) = self.client.new_message_id(session) else {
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
        crate::desktop::idle::note_activity(&self.client, cx);
        queued(
            "sidebar pin",
            self.client.set_sidebar_pin(session, channel, pinned),
            cx,
        )
    }

    fn set_age_consent(
        &self,
        session: SessionId,
        channel: ChannelId,
        agreed: bool,
        cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        let answer = ask(cx, owncord_client::ChannelError::Failed, async move {
            client.set_age_consent(session, channel, agreed).await
        });
        cx.background_executor().spawn(async move {
            (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, agreed, "age consent not saved"))
        })
    }

    fn manage_channels(
        &self,
        session: SessionId,
        op: owncord_client::types::ChannelOp,
        cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        let answer = ask(cx, owncord_client::ChannelError::Failed, async move {
            client.manage_channels(session, op).await
        });
        cx.background_executor().spawn(async move {
            (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, "the channels were not changed"))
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
        let asked = self
            .client
            .load_reaction_users(session, channel, message, emoji);
        read_back("reaction users", Level::DEBUG, asked, cx)
    }

    fn trusted_keys(&self, session: SessionId, user: UserId, _cx: &App) -> Option<Vec<TrustedKey>> {
        self.client.trusted_keys(session, user)
    }

    fn confirm_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
        cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        let saved = self.client.confirm_peer_key(session, user, key);
        cx.background_executor().spawn(saved)
    }

    fn forget_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
        cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        let saved = self.client.forget_peer_key(session, user, key);
        cx.background_executor().spawn(saved)
    }

    fn load_older(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.client.load_older(session, window) {
            tracing::debug!(error = %e, "older page not asked for");
        }
    }

    fn load_newer(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.client.load_newer(session, window) {
            tracing::debug!(error = %e, "newer page not asked for");
        }
    }

    fn retry_now(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.client.retry_now(session) {
            tracing::debug!(error = %e, "retry not asked for");
        }
    }

    fn release_history(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.client.release_history(session, window) {
            tracing::debug!(error = %e, "history not released");
        }
    }

    fn jump_to_present(&self, session: SessionId, window: WindowKey, _cx: &mut App) {
        if let Err(e) = self.client.jump_to_present(session, window) {
            tracing::debug!(error = %e, "present not asked for");
        }
    }

    fn mark_seen(&self, session: SessionId, channel: ChannelId, message: MessageId, _cx: &mut App) {
        if let Err(e) = self.client.mark_seen(session, channel, message) {
            tracing::debug!(error = %e, "read mark not sent");
        }
    }

    fn join_voice(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self.client.join_voice(session, channel) {
            self.join_not_sent(e, (session, channel), JoinBy::Channel, cx);
        }
    }

    fn keep_identity_key(&self, cx: &mut App) {
        self.keep_key_and_join(cx);
    }

    fn answer_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self.client.answer_dm_call(session, channel) {
            self.join_not_sent(e, (session, channel), JoinBy::Answer, cx);
        }
    }

    fn retry_microphone(&self, _: &mut App) {
        self.client.retry_microphone();
    }
    fn answer_call_with_video(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self.client.answer_dm_video_call(session, channel) {
            self.join_not_sent(e, (session, channel), JoinBy::VideoAnswer, cx);
        }
    }

    fn join_voice_with_password(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: SecretString,
        _cx: &mut App,
    ) -> bool {
        self.client
            .join_voice_with_password(session, channel, password)
            .inspect_err(|e| tracing::warn!(error = %e, "voice join not sent"))
            .is_ok()
    }

    fn cancel_voice_join(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        self.client.cancel_voice_join(session, channel);
    }

    fn peer_sound(&self, session: SessionId, user: UserId, _cx: &App) -> PeerSound {
        self.client.peer_sound(session, user)
    }

    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, _cx: &mut App) {
        let volume = PeerVolume::new(percent);
        if let Err(e) = self.client.set_peer_volume(session, user, volume) {
            tracing::debug!(error = %e, "volume not set");
        }
    }

    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, _cx: &mut App) {
        if let Err(e) = self.client.set_peer_muted(session, user, muted) {
            tracing::debug!(error = %e, "mute not set");
        }
    }

    fn decline_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        if let Err(e) = self
            .client
            .call_action(session, CallAction::Decline { channel })
        {
            not_queued("call decline", e, cx);
        }
    }

    fn start_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        ring::start_call(self, (session, channel), false, cx);
    }

    fn start_video_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        ring::start_call(self, (session, channel), true, cx);
    }

    fn ring_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        ring::ring_call(self, session, channel, cx);
    }

    fn voice_action(&self, session: SessionId, action: CallAction, cx: &mut App) {
        let answer = match self.client.call_action(session, action) {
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
        self.client.leave_voice(session);
    }

    fn set_voice_control(&self, control: VoiceControl, _cx: &mut App) {
        crate::voice::set_control(&self.client, control);
    }

    fn search(
        &self,
        session: SessionId,
        request: SearchRequest,
        cx: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        // The request reads over the transport, which needs tokio's reactor.
        match self.client.search(session, request) {
            Ok(reply) => ask(cx, SearchFailure::Network, reply),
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
        if let Err(e) = self.client.jump_to_message(session, window, message) {
            tracing::debug!(error = %e, "jump not asked for");
            let why = Text::new(Key::JumpFailed);
            Toast::new(ToastKind::Error, why).show(cx);
        }
    }

    fn set_presence(&self, session: SessionId, change: PresenceChange, cx: &mut App) {
        if let Err(e) = self.client.set_presence(session, change) {
            not_queued("status change", e, cx);
        }
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        if self.connect.log_out(session, cx) {
            leave(&self.models, session, cx);
        }
    }

    fn saved_servers(&self) -> Vec<SavedServer> {
        self.connect.saved_servers()
    }

    fn mark_server_read(&self, session: SessionId, cx: &mut App) {
        if let Err(e) = self.client.mark_server_read(session) {
            not_queued("mark server as read", e, cx);
        }
    }

    fn close_server(&self, session: SessionId, cx: &mut App) {
        if self.connect.close_server(session, cx) {
            leave(&self.models, session, cx);
        }
    }

    fn remove_server(&self, session: SessionId, cx: &mut App) {
        if self.connect.remove_server(session, cx) {
            leave(&self.models, session, cx);
        }
    }

    fn trust_certificate(&self, session: SessionId, pending: PendingCert, cx: &mut App) {
        self.connect.trust_for_session(session, pending, cx);
    }

    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App) {
        self.open_dm_then(session, user, |_, _, _| {}, cx);
    }

    fn call_person(&self, session: SessionId, user: UserId, cx: &mut App) {
        ring::call_person(self, session, user, cx);
    }

    fn dm_action(&self, session: SessionId, action: DmAction, done: DmDone, cx: &mut App) {
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        cx.spawn(async move |cx| {
            let answer = cx.update(|cx| {
                ask(cx, DmError::Failed, async move {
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
            let result = (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, "direct message change refused"));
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
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        cx.spawn(async move |cx| {
            let answer = cx.update(|cx| {
                ask(cx, DmError::Failed, async move {
                    client.create_group_dm(session, recipients, name).await
                })
            });
            // A runtime that is gone cancelled the call: the picker that
            // asked shows its generic failure. The group is shown by the
            // picker, which knows whether the viewer is still on `session`.
            let result = (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, "group direct message not created"));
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
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        cx.spawn(async move |cx| {
            let answer = cx.update(|cx| {
                ask(cx, DmError::Failed, async move {
                    client.accept_dm_request(session, request).await
                })
            });
            // A runtime that is gone cancelled the call: the row shows its
            // generic failure. The DM is shown by the Direct panel, which
            // knows whether the viewer is still on `session`.
            let result = (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, "message request not accepted"));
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
        crate::desktop::idle::note_activity(&self.client, cx);
        let client = self.client.clone();
        cx.spawn(async move |cx| {
            let answer = cx.update(|cx| {
                ask(cx, DmError::Failed, async move {
                    match how {
                        Dismissal::Ignore => client.ignore_dm_request(session, request).await,
                        Dismissal::Delete => client.delete_dm_request(session, request).await,
                        Dismissal::Block => client.block_dm_request(session, request).await,
                    }
                })
            });
            let result = (answer.await)
                .inspect_err(|e| tracing::warn!(error = %e, "message request not decided"));
            cx.update(|cx| done(result, cx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::ActionOutcome;

    use super::*;

    /// A read the client did not take, one it could not do and one whose
    /// session ended all answer nothing.
    #[gpui::test]
    async fn only_an_answer_that_came_is_read_back(cx: &mut gpui::TestAppContext) {
        let read = |asked| cx.update(|cx| read_back("pins", Level::WARN, asked, cx));
        let answered = |answer| {
            let (tx, rx) = oneshot::channel();
            tx.send(answer).unwrap();
            Ok(rx)
        };
        let lost = || oneshot::channel().1;
        assert_eq!(read(answered(Ok(7))).await, Some(7));
        assert_eq!(read(answered(Err("no connection"))).await, None);
        assert_eq!(read(Ok(lost())).await, None);
        assert_eq!(read(Err(ClientError::NoSession)).await, None);
    }

    /// The same for the answer to a command.
    #[gpui::test]
    async fn a_command_that_was_not_queued_has_no_answer(cx: &mut gpui::TestAppContext) {
        let answer = |sent| cx.update(|cx| queued("forward", sent, cx));
        let (tx, rx) = oneshot::channel();
        tx.send(ActionOutcome::Done).unwrap();
        assert_eq!(answer(Ok(rx)).await, Some(ActionOutcome::Done));
        let lost = oneshot::channel().1;
        assert_eq!(answer(Ok(lost)).await, None);
        assert_eq!(answer(Err(ClientError::Busy)).await, None);
    }
}
