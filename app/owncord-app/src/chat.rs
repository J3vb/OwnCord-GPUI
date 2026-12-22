//! `ChatActions` over `ClientHandle`.

use feat_chat::{
    ChatActions, Dismissal, DmAction, DmDone, GroupCreated, RequestAccepted, SendRejected,
};
use feat_connect::ConnectBackend as _;
use gpui::{App, AppContext as _, WeakEntity};
use owncord_bridge::spawn_tokio;
use owncord_client::settings::registry;
use owncord_client::types::{
    ChannelId, ClientMessageId, DmRequestId, MessageAction, MessageId, PeerVolume, PendingCert,
    ReplyTo, SavedDraft, SearchFailure, SearchPage, SearchRequest, SecretString, SessionId, UserId,
    UserStatus, WindowKey,
};
use owncord_client::{ClientError, ClientHandle, DmError, PeerSound, SavedServer, SettingGroup};
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{ViewModels, VoiceControl};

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

impl ChatActions for ClientChat {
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
    ) -> Result<(), SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        // The local echo and its fate arrive through the deltas; the ticket
        // is for callers that wait on the outbox.
        self.0
            .send_message(session, channel, text)
            .map(drop)
            .map_err(|e| {
                tracing::warn!(error = %e, "message not queued");
                match e {
                    ClientError::Busy => SendRejected::Busy,
                    _ => SendRejected::NoSession,
                }
            })
    }

    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        cx: &mut App,
    ) -> Result<(), SendRejected> {
        crate::idle::note_activity(&self.0, cx);
        self.0
            .send_reply(session, channel, text, to)
            .map(drop)
            .map_err(|e| {
                tracing::warn!(error = %e, "reply not queued");
                match e {
                    ClientError::Busy => SendRejected::Busy,
                    _ => SendRejected::NoSession,
                }
            })
    }

    fn retry_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        if let Err(e) = self.0.retry_message(session, id) {
            tracing::warn!(error = %e, "retry not queued");
        }
    }

    fn discard_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App) {
        crate::idle::note_activity(&self.0, cx);
        if let Err(e) = self.0.discard_message(session, id) {
            tracing::warn!(error = %e, "delete of a failed message not queued");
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
            tracing::warn!(error = %e, "channels not marked as read");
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
        use owncord_client::types::JumpLanding;
        let rx = match self.0.load_thread(session, thread) {
            Ok(rx) => rx,
            Err(e) => {
                tracing::warn!(error = %e, "thread not read");
                return gpui::Task::ready(JumpLanding::Failed);
            }
        };
        cx.background_executor()
            .spawn(async move { rx.await.unwrap_or(JumpLanding::Failed) })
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

    fn join_voice(&self, session: SessionId, channel: ChannelId, _cx: &mut App) {
        if let Err(e) = self.0.join_voice(session, channel) {
            tracing::warn!(error = %e, "voice join not sent");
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

    fn leave_voice(&self, session: SessionId, _cx: &mut App) {
        self.0.leave_voice(session);
    }

    fn set_voice_control(&self, control: VoiceControl, _cx: &mut App) {
        match control {
            VoiceControl::Mute(muted) => self.0.set_voice_muted(muted),
            VoiceControl::Deafen(deafened) => self.0.set_voice_deafened(deafened),
        }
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

    fn set_presence(
        &self,
        session: SessionId,
        status: Option<UserStatus>,
        custom_status: Option<String>,
        _cx: &mut App,
    ) {
        if let Err(e) = self.0.set_presence(session, status, custom_status) {
            tracing::warn!(error = %e, "status change not queued");
        }
    }

    fn log_out(&self, session: SessionId, cx: &mut App) {
        self.1.log_out(session, cx);
    }

    fn saved_servers(&self) -> Vec<SavedServer> {
        self.1.saved_servers()
    }

    fn mark_server_read(&self, session: SessionId, _cx: &mut App) {
        if let Err(e) = self.0.mark_server_read(session) {
            tracing::warn!(error = %e, "server not marked as read");
        }
    }

    fn close_server(&self, session: SessionId, cx: &mut App) {
        self.1.close_server(session, cx);
    }

    fn remove_server(&self, session: SessionId, cx: &mut App) {
        self.1.remove_server(session, cx);
    }

    fn trust_certificate(&self, session: SessionId, pending: PendingCert, cx: &mut App) {
        self.1.trust_for_session(session, pending, cx);
    }

    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App) {
        let client = self.0.clone();
        let models = self.2.clone();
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
                        if n.session() == Some(session) && n.open_dm_popup(channel) {
                            cx.notify();
                        }
                    });
                })
                .ok();
        })
        .detach();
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
