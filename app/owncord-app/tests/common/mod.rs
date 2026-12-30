//! The chat's actions for tests that draw the whole window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use feat_chat::ChatActions;
use gpui::App;
use owncord_client::types::{
    CallAction, ChannelId, ClientMessageId, KeyChange, MessageId, SearchFailure, SearchPage,
    SearchRequest, SessionId, TrustedKey, UserId, WindowKey,
};
use owncord_viewmodel::fixtures;

/// Answers nothing, and keeps the calls that were picked up or declined.
#[derive(Default)]
pub struct Chat {
    /// The calls answered: (session, DM, picked up).
    pub calls: Rc<RefCell<Vec<(u64, i64, bool)>>>,
    /// The calls started (`true`) or rung again.
    pub rings: Rc<RefCell<Vec<(i64, bool)>>>,
    /// DM calls joined with video, and whether the user started them.
    pub videos: RefCell<Vec<(i64, bool)>>,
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
        session: SessionId,
        _: ChannelId,
        _: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn close_server(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
        Vec::new()
    }
    fn mark_server_read(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn remove_server(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn trust_certificate(
        &self,
        session: SessionId,
        _: owncord_client::types::PendingCert,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn read_requests(&self, session: SessionId, _: &mut gpui::App) {
        fixtures::here(session);
    }
    fn send_message(
        &self,
        session: SessionId,
        _: ChannelId,
        text: String,
        _: &mut App,
    ) -> Result<feat_chat::SendAnswer, feat_chat::SendRejected> {
        fixtures::here(session);
        self.sent.borrow_mut().push(text);
        Ok(feat_chat::SendAnswer::ready(Ok(())))
    }
    fn send_reply(
        &self,
        session: SessionId,
        _: ChannelId,
        _: String,
        _: owncord_client::types::ReplyTo,
        _: &mut App,
    ) -> Result<feat_chat::SendAnswer, feat_chat::SendRejected> {
        fixtures::here(session);
        Ok(feat_chat::SendAnswer::ready(Ok(())))
    }
    fn poll_action(
        &self,
        session: SessionId,
        _: owncord_client::types::PollAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn forward(
        &self,
        session: SessionId,
        _: owncord_client::types::ForwardAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn new_message_id(
        &self,
        session: SessionId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn thread_action(
        &self,
        session: SessionId,
        _: owncord_client::types::ThreadAction,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn load_reaction_users(
        &self,
        session: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: &str,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn load_message(
        &self,
        session: SessionId,
        _: ChannelId,
        _: MessageId,
        _: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn load_thread(
        &self,
        session: SessionId,
        _: ChannelId,
        _: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        fixtures::here(session);
        gpui::Task::ready(owncord_client::types::JumpLanding::Failed)
    }
    fn load_threads(
        &self,
        session: SessionId,
        _: ChannelId,
        _: owncord_client::types::ThreadQuery,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ThreadPage>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn load_pins(
        &self,
        session: SessionId,
        _: ChannelId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn trusted_keys(&self, session: SessionId, _: UserId, _: &App) -> Option<Vec<TrustedKey>> {
        fixtures::here(session);
        self.keys.borrow().clone()
    }
    fn confirm_key(
        &self,
        session: SessionId,
        _: UserId,
        key: &str,
        _: &mut App,
    ) -> gpui::Task<KeyChange> {
        fixtures::here(session);
        self.key_change(key, true)
    }
    fn forget_key(
        &self,
        session: SessionId,
        _: UserId,
        key: &str,
        _: &mut App,
    ) -> gpui::Task<KeyChange> {
        fixtures::here(session);
        self.key_change(key, false)
    }
    fn retry_message(&self, session: SessionId, _: ClientMessageId, _: &mut App) {
        fixtures::here(session);
    }
    fn discard_message(&self, session: SessionId, _: ClientMessageId, _: &mut App) {
        fixtures::here(session);
    }
    fn keep_draft(
        &self,
        session: SessionId,
        _: ChannelId,
        _: owncord_client::types::SavedDraft,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn mark_read(&self, session: SessionId, _: Vec<ChannelId>, _: &mut App) {
        fixtures::here(session);
    }
    fn typing(&self, session: SessionId, _: ChannelId, _: &mut gpui::App) {
        fixtures::here(session);
    }
    fn message_action(
        &self,
        session: SessionId,
        _: ChannelId,
        _: owncord_client::types::MessageId,
        _: owncord_client::types::MessageAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        gpui::Task::ready(None)
    }
    fn load_older(&self, session: SessionId, _: WindowKey, _: &mut App) {
        fixtures::here(session);
    }
    fn load_newer(&self, session: SessionId, _: WindowKey, _: &mut App) {
        fixtures::here(session);
    }
    fn release_history(&self, session: SessionId, _: WindowKey, _: &mut App) {
        fixtures::here(session);
    }
    fn jump_to_present(&self, session: SessionId, _: WindowKey, _: &mut App) {
        fixtures::here(session);
    }
    fn mark_seen(&self, session: SessionId, _: ChannelId, _: MessageId, _: &mut App) {
        fixtures::here(session);
    }
    fn set_presence(
        &self,
        session: SessionId,
        _: owncord_client::types::PresenceChange,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn retry_now(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn join_voice(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.joined.borrow_mut().push(channel.get());
    }
    fn voice_action(&self, session: SessionId, action: CallAction, _: &mut App) {
        fixtures::here(session);
        self.voice.borrow_mut().push(action);
    }
    fn answer_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        (self.calls.borrow_mut()).push((session.get(), channel.get(), true));
    }
    fn decline_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        (self.calls.borrow_mut()).push((session.get(), channel.get(), false));
    }
    fn start_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.rings.borrow_mut().push((channel.get(), true));
    }
    fn answer_call_with_video(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.videos.borrow_mut().push((channel.get(), false));
    }
    fn start_video_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.videos.borrow_mut().push((channel.get(), true));
    }
    fn ring_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.rings.borrow_mut().push((channel.get(), false));
    }
    fn leave_voice(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
        self.left.set(self.left.get() + 1);
    }
    fn set_voice_control(&self, _: owncord_viewmodel::VoiceControl, _: &mut App) {}
    fn log_out(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn open_dm(&self, session: SessionId, _: owncord_client::types::UserId, _: &mut App) {
        fixtures::here(session);
    }
    fn dm_action(
        &self,
        session: SessionId,
        _: feat_chat::DmAction,
        _: feat_chat::DmDone,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn create_group_dm(
        &self,
        session: SessionId,
        _: Vec<owncord_client::types::UserId>,
        _: String,
        _: feat_chat::GroupCreated,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn accept_request(
        &self,
        session: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::RequestAccepted,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn dismiss_request(
        &self,
        session: SessionId,
        _: owncord_client::types::DmRequestId,
        _: feat_chat::Dismissal,
        _: feat_chat::DmDone,
        _: &mut App,
    ) {
        fixtures::here(session);
    }
    fn search(
        &self,
        session: SessionId,
        _: SearchRequest,
        _: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        fixtures::here(session);
        gpui::Task::ready(Err(SearchFailure::Other))
    }
    fn jump_to_message(&self, session: SessionId, _: WindowKey, _: MessageId, _: &mut App) {
        fixtures::here(session);
    }
}
