//! The chat's actions for tests that draw the whole window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use feat_chat::ChatActions;
use gpui::App;
use owncord_client::types::{
    CallAction, ChannelId, ClientMessageId, KeyChange, MessageId, SearchFailure, SearchPage,
    SearchRequest, SessionId, TrustedKey, UserId, WindowKey,
};

/// Answers nothing, and keeps the calls that were picked up or declined.
#[derive(Default)]
pub struct Chat {
    /// The calls answered: (session, DM, picked up).
    pub calls: Rc<RefCell<Vec<(u64, i64, bool)>>>,
    /// The calls started (`true`) or rung again.
    pub rings: Rc<RefCell<Vec<(i64, bool)>>>,
    /// The calls left.
    pub left: Rc<Cell<u32>>,
    /// What was asked of the voice channels.
    pub voice: Rc<RefCell<Vec<CallAction>>>,
    /// The voice channels joined.
    pub joined: Rc<RefCell<Vec<i64>>>,
    /// The messages sent.
    pub sent: Rc<RefCell<Vec<String>>>,
    /// The keys trusted for everybody; `None`: they cannot be read.
    pub keys: Rc<RefCell<Option<Vec<TrustedKey>>>>,
    /// The keys confirmed (`true`) or forgotten.
    pub key_asks: Rc<RefCell<Vec<(String, bool)>>>,
    /// What those answer; [`KeyChange::Done`] without one.
    pub key_answer: Rc<Cell<Option<KeyChange>>>,
}

impl Chat {
    fn key_change(&self, key: &str, confirm: bool) -> gpui::Task<KeyChange> {
        self.key_asks.borrow_mut().push((key.to_owned(), confirm));
        let answer = self.key_answer.get().unwrap_or(KeyChange::Done);
        if let Some(keys) = self.keys.borrow_mut().as_mut()
            && matches!(answer, KeyChange::Done | KeyChange::NotSaved)
        {
            if confirm {
                keys.iter_mut()
                    .filter(|k| *k.key == *key)
                    .for_each(|k| k.confirmed = true);
            } else {
                keys.retain(|k| *k.key != *key);
            }
        }
        gpui::Task::ready(answer)
    }
}

impl ChatActions for Chat {
    fn set_sidebar_pin(
        &self,
        _: SessionId,
        _: ChannelId,
        _: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn close_server(&self, _: SessionId, _: &mut App) {}
    fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
        Vec::new()
    }
    fn mark_server_read(&self, _: SessionId, _: &mut App) {}
    fn remove_server(&self, _: SessionId, _: &mut App) {}
    fn trust_certificate(&self, _: SessionId, _: owncord_client::types::PendingCert, _: &mut App) {}
    fn read_requests(&self, _: SessionId, _: &mut gpui::App) {}
    fn send_message(
        &self,
        _: SessionId,
        _: ChannelId,
        text: String,
        _: &mut App,
    ) -> Result<feat_chat::SendAnswer, feat_chat::SendRejected> {
        self.sent.borrow_mut().push(text);
        Ok(feat_chat::SendAnswer::ready(Ok(())))
    }
    fn send_reply(
        &self,
        _: SessionId,
        _: ChannelId,
        _: String,
        _: owncord_client::types::ReplyTo,
        _: &mut App,
    ) -> Result<feat_chat::SendAnswer, feat_chat::SendRejected> {
        Ok(feat_chat::SendAnswer::ready(Ok(())))
    }
    fn poll_action(
        &self,
        _: SessionId,
        _: owncord_client::types::PollAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn forward(
        &self,
        _: SessionId,
        _: owncord_client::types::ForwardAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn new_message_id(
        &self,
        _: SessionId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
        gpui::Task::ready(None)
    }
    fn thread_action(
        &self,
        _: SessionId,
        _: owncord_client::types::ThreadAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn load_reaction_users(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: &str,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        gpui::Task::ready(None)
    }
    fn load_message(
        &self,
        _: SessionId,
        _: ChannelId,
        _: MessageId,
        _: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        gpui::Task::ready(None)
    }
    fn load_thread(
        &self,
        _: SessionId,
        _: ChannelId,
        _: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        gpui::Task::ready(owncord_client::types::JumpLanding::Failed)
    }
    fn load_threads(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::ThreadQuery,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ThreadPage>> {
        gpui::Task::ready(None)
    }
    fn load_pins(
        &self,
        _: SessionId,
        _: ChannelId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        gpui::Task::ready(None)
    }
    fn trusted_keys(&self, _: SessionId, _: UserId, _: &App) -> Option<Vec<TrustedKey>> {
        self.keys.borrow().clone()
    }
    fn confirm_key(
        &self,
        _: SessionId,
        _: UserId,
        key: &str,
        _: &mut App,
    ) -> gpui::Task<KeyChange> {
        self.key_change(key, true)
    }
    fn forget_key(&self, _: SessionId, _: UserId, key: &str, _: &mut App) -> gpui::Task<KeyChange> {
        self.key_change(key, false)
    }
    fn retry_message(&self, _: SessionId, _: ClientMessageId, _: &mut App) {}
    fn discard_message(&self, _: SessionId, _: ClientMessageId, _: &mut App) {}
    fn keep_draft(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::SavedDraft,
        _: &mut App,
    ) {
    }
    fn mark_read(&self, _: SessionId, _: Vec<ChannelId>, _: &mut App) {}
    fn typing(&self, _: SessionId, _: ChannelId, _: &mut gpui::App) {}
    fn message_action(
        &self,
        _: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: owncord_client::types::MessageAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        gpui::Task::ready(None)
    }
    fn load_older(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn load_newer(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn release_history(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn jump_to_present(&self, _: SessionId, _: WindowKey, _: &mut App) {}
    fn mark_seen(&self, _: SessionId, _: ChannelId, _: MessageId, _: &mut App) {}
    fn set_presence(&self, _: SessionId, _: owncord_client::types::PresenceChange, _: &mut App) {}
    fn retry_now(&self, _: SessionId, _: &mut App) {}
    fn join_voice(&self, _: SessionId, channel: ChannelId, _: &mut App) {
        self.joined.borrow_mut().push(channel.get());
    }
    fn voice_action(&self, _: SessionId, action: CallAction, _: &mut App) {
        self.voice.borrow_mut().push(action);
    }
    fn answer_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        (self.calls.borrow_mut()).push((session.get(), channel.get(), true));
    }
    fn decline_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        (self.calls.borrow_mut()).push((session.get(), channel.get(), false));
    }
    fn start_call(&self, _: SessionId, channel: ChannelId, _: &mut App) {
        self.rings.borrow_mut().push((channel.get(), true));
    }
    fn ring_call(&self, _: SessionId, channel: ChannelId, _: &mut App) {
        self.rings.borrow_mut().push((channel.get(), false));
    }
    fn leave_voice(&self, _: SessionId, _: &mut App) {
        self.left.set(self.left.get() + 1);
    }
    fn set_voice_control(&self, _: owncord_viewmodel::VoiceControl, _: &mut App) {}
    fn log_out(&self, _: SessionId, _: &mut App) {}
    fn open_dm(&self, _: SessionId, _: owncord_client::types::UserId, _: &mut App) {}
    fn dm_action(&self, _: SessionId, _: feat_chat::DmAction, _: feat_chat::DmDone, _: &mut App) {}
    fn create_group_dm(
        &self,
        _: SessionId,
        _: Vec<owncord_client::types::UserId>,
        _: String,
        _: feat_chat::GroupCreated,
        _: &mut App,
    ) {
    }
    fn accept_request(
        &self,
        _: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::RequestAccepted,
        _: &mut App,
    ) {
    }
    fn dismiss_request(
        &self,
        _: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::Dismissal,
        _: feat_chat::DmDone,
        _: &mut App,
    ) {
    }
    fn search(
        &self,
        _: SessionId,
        _: SearchRequest,
        _: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        gpui::Task::ready(Err(SearchFailure::Other))
    }
    fn jump_to_message(&self, _: SessionId, _: WindowKey, _: MessageId, _: &mut App) {}
}
