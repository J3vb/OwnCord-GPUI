//! Server shell interaction: the keyboard path (composer, Alt+Up/Down
//! channel navigation) and the option-D layout at three window sizes.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_chat::{ChatActions, SendAnswer, SendRejected, ServerShell};
use gpui::{
    App, AppContext as _, Bounds, Entity, Modifiers, MouseButton, Pixels, ScrollDelta, ScrollEvent,
    Size, TestAppContext, VisualTestContext, point, px, size,
};
use owncord_client::invites::{Invite, InviteCall};
use owncord_client::moderation::ModerationError;
use owncord_client::types::{
    CallStatus, ChannelId, ClientMessageId, MessageAction, MessageId, PresenceChange, ReplyTo,
    SEARCH_PAGE, SearchFailure, SearchPage, SearchRequest, SearchSort, SessionId, UserStatus,
    WindowKey,
};
use owncord_viewmodel::{ViewModels, VoiceControl, fixtures};

thread_local! {
    /// Developer mode, off as each test starts (each runs on its own thread).
    static DEVELOPER_MODE: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct Sent {
    sends: RefCell<Vec<(SessionId, ChannelId, String)>>,
    reject: Cell<Option<SendRejected>>,
    /// Poll asks, in order, how each one ends (`None`: not sent), and when.
    polls: RefCell<Vec<owncord_client::types::PollAction>>,
    poll_outcome: Cell<Option<owncord_client::types::ActionOutcome>>,
    poll_wait: Cell<Duration>,
    /// How many message ids were asked for.
    message_ids: Cell<u8>,
    /// What was forwarded, and the answers to come (then: it worked).
    forwards: RefCell<Vec<owncord_client::types::ForwardAction>>,
    forward_outcomes: RefCell<VecDeque<Option<owncord_client::types::ActionOutcome>>>,
    /// Paging asks, in order: ("older" | "newer" | "release", channel).
    paging: RefCell<Vec<(&'static str, ChannelId)>>,
    /// Status changes, in order.
    statuses: RefCell<Vec<PresenceChange>>,
    /// Retry now presses, by session.
    retries: RefCell<Vec<SessionId>>,
    /// Voice asks, in order: joins, leaves and controls.
    voice: RefCell<Vec<VoiceAsk>>,
    /// Log outs, by session.
    log_outs: RefCell<Vec<SessionId>>,
    /// Message actions, in order, and how long each takes, as a thread's do.
    actions: RefCell<Vec<(ChannelId, MessageId, MessageAction)>>,
    action_wait: Cell<Duration>,
    /// "Message" asks: (session, user).
    message_asks: RefCell<Vec<(SessionId, owncord_client::types::UserId)>>,
    /// Stickers sent, in order.
    stickers: RefCell<Vec<(ChannelId, String, Option<ReplyTo>)>>,
    /// Replies sent, in order.
    replies: RefCell<Vec<(ChannelId, String, ReplyTo)>>,
    /// The pins the server has, and how many times they were read.
    pins: RefCell<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>,
    pin_reads: Cell<usize>,
    /// Reads of the pins that are to fail, and how long each read takes.
    pin_failures: Cell<usize>,
    pin_wait: Cell<Duration>,
    /// The media window's reads.
    media: media::Asked,
    /// Thread list pages asked, in order, and the answers to come: how long
    /// each takes, and what it brings.
    thread_lists: RefCell<Vec<(ChannelId, owncord_client::types::ThreadQuery)>>,
    thread_pages: RefCell<VecDeque<(Duration, Option<owncord_client::types::ThreadPage>)>>,
    /// Who reacted, served for any emoji, and the reads: (message, emoji).
    reaction_users: RefCell<Vec<owncord_client::types::ReactionUser>>,
    reaction_reads: RefCell<Vec<(MessageId, String)>>,
    /// Thread actions, in order, and the answer to give (`None`: done).
    thread_actions: RefCell<Vec<owncord_client::types::ThreadAction>>,
    thread_outcome: Cell<Option<owncord_client::types::ActionOutcome>>,
    /// Invite calls, in order, the answers to give (none: an empty one), and
    /// how long each takes.
    invites: RefCell<Vec<InviteCall>>,
    invite_answers: RefCell<VecDeque<Result<Vec<Invite>, ModerationError>>>,
    invite_wait: Cell<Duration>,
    /// Typing signals asked for, in order.
    typing: RefCell<Vec<ChannelId>>,
    /// Searches asked, in order.
    searches: RefCell<Vec<(SessionId, SearchRequest)>>,
    /// The replies to come, one per search: how long it takes, and what.
    search_replies: RefCell<VecDeque<(Duration, Result<SearchPage, SearchFailure>)>>,
    /// Jumps asked, in order.
    jumps: RefCell<Vec<(SessionId, WindowKey, MessageId)>>,
    /// Retry and Delete presses on failed messages, in order.
    failed_presses: RefCell<Vec<(&'static str, ClientMessageId)>>,
    /// Drafts handed over to keep, in order.
    drafts: RefCell<Vec<(ChannelId, owncord_client::types::SavedDraft)>>,
    /// Marks as read, in order.
    marks_read: RefCell<Vec<Vec<ChannelId>>>,
    /// Joins with a password, in order.
    password_joins: RefCell<Vec<(ChannelId, String)>>,
    /// How often the user chose a file for their key.
    keys_kept: Cell<usize>,
    /// How the people whose volume was changed play.
    peer_sounds: RefCell<HashMap<owncord_client::types::UserId, owncord_client::PeerSound>>,
    /// Sessions closed, removed or read, and certificates trusted, in order.
    server_calls: RefCell<Vec<String>>,
    /// The saved servers.
    saved_servers: RefCell<Vec<owncord_client::SavedServer>>,
    /// Sidebar pins asked, in order, and the answer to give.
    sidebar_pins: RefCell<Vec<(ChannelId, bool)>>,
    sidebar_pin_outcome: Cell<Option<owncord_client::types::ActionOutcome>>,
    /// Age consents asked, in order, and the answers to come: how long each
    /// takes, and what it is (done at once without one).
    age_asks: RefCell<Vec<(ChannelId, bool)>>,
    age_answers: RefCell<VecDeque<(Duration, Result<(), owncord_client::ChannelError>)>>,
    /// Channel changes asked, in order, and the answers to come (done at once
    /// without one).
    managed: RefCell<Vec<owncord_client::types::ChannelOp>>,
    manage_answers: RefCell<VecDeque<Result<(), owncord_client::ChannelError>>>,
    /// Conversations read as far as they were seen, in order.
    seen_reads: RefCell<Vec<(ChannelId, MessageId)>>,
    /// Threads read alone, in order, and how such a read ends.
    thread_reads: RefCell<Vec<ChannelId>>,
    thread_landing: Cell<Option<owncord_client::types::JumpLanding>>,
    /// The outbox's refusal of a queued message, if any.
    refusal: Cell<Option<SendRejected>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceAsk {
    Join(SessionId, ChannelId),
    CancelJoin(SessionId, ChannelId),
    Leave(SessionId),
    Control(VoiceControl),
    Microphone,
}

impl Sent {
    /// `thread_outcome`, once `action_wait` is over.
    fn outcome(&self, cx: &App) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        use owncord_client::types::ActionOutcome;
        let outcome = Some(self.thread_outcome.get().unwrap_or(ActionOutcome::Done));
        let wait = self.action_wait.get();
        if wait.is_zero() {
            return gpui::Task::ready(outcome);
        }
        let timer = cx.background_executor().timer(wait);
        cx.spawn(async move |_| {
            timer.await;
            outcome
        })
    }
}

struct Chat(Rc<Sent>);

impl ChatActions for Chat {
    fn report_message(
        &self,
        _: &Entity<owncord_ui::OverlayHost>,
        session: SessionId,
        row: &owncord_client::types::MessageRow,
        _: &mut gpui::Window,
        _: &mut App,
    ) {
        let message = row.server_id().unwrap().get();
        let call = format!("report {message} on {}", session.get());
        self.0.server_calls.borrow_mut().push(call);
    }
    fn purge_messages(
        &self,
        _: &Entity<owncord_ui::OverlayHost>,
        session: SessionId,
        channel: ChannelId,
        name: gpui::SharedString,
        _: &mut gpui::Window,
        _: &mut App,
    ) {
        fixtures::here(session);
        let call = format!("purge {channel} {name}");
        self.0.server_calls.borrow_mut().push(call);
    }
    fn developer_mode(&self) -> bool {
        DEVELOPER_MODE.get()
    }
    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        if let Some(rejected) = self.0.reject.get() {
            return Err(rejected);
        }
        self.0.sends.borrow_mut().push((session, channel, text));
        Ok(SendAnswer::ready(self.0.refusal.get().map_or(Ok(()), Err)))
    }
    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        fixtures::here(session);
        self.0.replies.borrow_mut().push((channel, text, to));
        Ok(SendAnswer::ready(Ok(())))
    }
    fn send_sticker(
        &self,
        session: SessionId,
        channel: ChannelId,
        sticker: owncord_client::types::MessageSticker,
        to: Option<ReplyTo>,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        fixtures::here(session);
        if let Some(rejected) = self.0.reject.get() {
            return Err(rejected);
        }
        self.0
            .stickers
            .borrow_mut()
            .push((channel, sticker.name, to));
        Ok(SendAnswer::ready(Ok(())))
    }
    fn retry_message(&self, session: SessionId, id: ClientMessageId, _: &mut App) {
        fixtures::here(session);
        self.0.failed_presses.borrow_mut().push(("retry", id));
    }
    fn discard_message(&self, session: SessionId, id: ClientMessageId, _: &mut App) {
        fixtures::here(session);
        self.0.failed_presses.borrow_mut().push(("delete", id));
    }
    fn keep_draft(
        &self,
        session: SessionId,
        channel: ChannelId,
        draft: owncord_client::types::SavedDraft,
        _: &mut App,
    ) {
        fixtures::here(session);
        self.0.drafts.borrow_mut().push((channel, draft));
    }
    fn mark_read(&self, session: SessionId, channels: Vec<ChannelId>, _: &mut App) {
        fixtures::here(session);
        self.0.marks_read.borrow_mut().push(channels);
    }
    fn typing(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.0.typing.borrow_mut().push(channel);
    }
    fn poll_action(
        &self,
        session: SessionId,
        action: owncord_client::types::PollAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.polls.borrow_mut().push(action);
        polls::answer(&self.0, cx)
    }
    fn forward(
        &self,
        session: SessionId,
        action: owncord_client::types::ForwardAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.forwards.borrow_mut().push(action);
        let next = self.0.forward_outcomes.borrow_mut().pop_front();
        let done = Some(owncord_client::types::ActionOutcome::Done);
        gpui::Task::ready(next.unwrap_or(done))
    }
    fn new_message_id(
        &self,
        session: SessionId,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>> {
        fixtures::here(session);
        let n = self.0.message_ids.get() + 1;
        self.0.message_ids.set(n);
        gpui::Task::ready(owncord_client::types::ClientMessageId::new(
            1_773_484_200_000,
            [n; 16],
        ))
    }
    fn thread_action(
        &self,
        session: SessionId,
        action: owncord_client::types::ThreadAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.thread_actions.borrow_mut().push(action);
        self.0.outcome(cx)
    }
    fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.sidebar_pins.borrow_mut().push((channel, pinned));
        gpui::Task::ready(self.0.sidebar_pin_outcome.get())
    }
    fn set_age_consent(
        &self,
        session: SessionId,
        channel: ChannelId,
        agreed: bool,
        cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        fixtures::here(session);
        self.0.age_asks.borrow_mut().push((channel, agreed));
        let (wait, answer) = (self.0.age_answers.borrow_mut())
            .pop_front()
            .unwrap_or((Duration::ZERO, Ok(())));
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            answer
        })
    }
    fn manage_channels(
        &self,
        session: SessionId,
        op: owncord_client::types::ChannelOp,
        _: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        fixtures::here(session);
        self.0.managed.borrow_mut().push(op);
        let answer = self.0.manage_answers.borrow_mut().pop_front();
        gpui::Task::ready(answer.unwrap_or(Ok(())))
    }
    fn invites(
        &self,
        session: SessionId,
        call: InviteCall,
        cx: &mut App,
    ) -> gpui::Task<Result<Vec<Invite>, ModerationError>> {
        fixtures::here(session);
        self.0.invites.borrow_mut().push(call);
        let answer = self.0.invite_answers.borrow_mut().pop_front();
        let timer = cx.background_executor().timer(self.0.invite_wait.get());
        cx.background_executor().spawn(async move {
            timer.await;
            answer.unwrap_or_else(|| Ok(Vec::new()))
        })
    }
    fn load_reaction_users(
        &self,
        session: SessionId,
        _: ChannelId,
        message: MessageId,
        emoji: &str,
        _: &mut App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        fixtures::here(session);
        self.0
            .reaction_reads
            .borrow_mut()
            .push((message, emoji.to_owned()));
        gpui::Task::ready(Some(self.0.reaction_users.borrow().clone()))
    }
    fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
        _: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        fixtures::here(session);
        self.0.thread_reads.borrow_mut().push(thread);
        gpui::Task::ready(
            self.0
                .thread_landing
                .get()
                .unwrap_or(owncord_client::types::JumpLanding::Failed),
        )
    }
    fn load_message(
        &self,
        session: SessionId,
        _: ChannelId,
        message: MessageId,
        _: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        fixtures::here(session);
        let found = self
            .0
            .pins
            .borrow()
            .iter()
            .find(|r| r.server_id() == Some(message))
            .cloned();
        gpui::Task::ready(found)
    }
    fn load_threads(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: owncord_client::types::ThreadQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ThreadPage>> {
        fixtures::here(session);
        self.0.thread_lists.borrow_mut().push((channel, query));
        let (wait, page) = (self.0.thread_pages.borrow_mut())
            .pop_front()
            .unwrap_or_default();
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            page
        })
    }
    fn load_media(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: owncord_client::channel_media::MediaQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::channel_media::ChannelMediaPage>> {
        fixtures::here(session);
        self.0.media.page(channel, query, cx)
    }
    fn load_media_months(
        &self,
        session: SessionId,
        _: ChannelId,
        query: owncord_client::channel_media::MediaQuery,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::channel_media::ChannelMediaMonths>> {
        fixtures::here(session);
        self.0.media.months(query)
    }
    fn load_storage(
        &self,
        session: SessionId,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::my_uploads::StorageUsage>> {
        fixtures::here(session);
        gpui::Task::ready(Some(media::STORAGE))
    }
    fn load_pins(
        &self,
        session: SessionId,
        _: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        fixtures::here(session);
        self.0.pin_reads.set(self.0.pin_reads.get() + 1);
        let failures = self.0.pin_failures.get();
        self.0.pin_failures.set(failures.saturating_sub(1));
        let pins = (failures == 0).then(|| self.0.pins.borrow().clone());
        let wait = self.0.pin_wait.get();
        if wait.is_zero() {
            return gpui::Task::ready(pins);
        }
        let timer = cx.background_executor().timer(wait);
        cx.background_executor().spawn(async move {
            timer.await;
            pins
        })
    }
    fn read_requests(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.actions.borrow_mut().push((channel, message, action));
        self.0.outcome(cx)
    }
    fn load_older(&self, session: SessionId, w: WindowKey, _: &mut App) {
        fixtures::here(session);
        self.0.paging.borrow_mut().push(("older", w.0));
    }
    fn load_newer(&self, session: SessionId, w: WindowKey, _: &mut App) {
        fixtures::here(session);
        self.0.paging.borrow_mut().push(("newer", w.0));
    }
    fn release_history(&self, session: SessionId, w: WindowKey, _: &mut App) {
        fixtures::here(session);
        self.0.paging.borrow_mut().push(("release", w.0));
    }
    fn jump_to_present(&self, session: SessionId, w: WindowKey, _: &mut App) {
        fixtures::here(session);
        self.0.paging.borrow_mut().push(("present", w.0));
    }
    fn mark_seen(&self, session: SessionId, channel: ChannelId, message: MessageId, _: &mut App) {
        fixtures::here(session);
        self.0.seen_reads.borrow_mut().push((channel, message));
    }
    fn set_presence(&self, session: SessionId, change: PresenceChange, _: &mut App) {
        fixtures::here(session);
        self.0.statuses.borrow_mut().push(change);
    }
    fn retry_now(&self, session: SessionId, _: &mut App) {
        self.0.retries.borrow_mut().push(session);
    }
    fn join_voice(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        self.voice(VoiceAsk::Join(session, channel));
    }
    fn join_voice_with_password(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: owncord_client::types::SecretString,
        _: &mut App,
    ) -> bool {
        fixtures::here(session);
        use owncord_client::types::ExposeSecret as _;
        let password = password.expose_secret().to_owned();
        self.0.password_joins.borrow_mut().push((channel, password));
        true
    }
    fn cancel_voice_join(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        self.voice(VoiceAsk::CancelJoin(session, channel));
    }
    fn keep_identity_key(&self, _: &mut App) {
        self.0.keys_kept.set(self.0.keys_kept.get() + 1);
    }
    fn peer_sound(
        &self,
        session: SessionId,
        user: owncord_client::types::UserId,
        _: &App,
    ) -> owncord_client::PeerSound {
        fixtures::here(session);
        let saved = self.0.peer_sounds.borrow().get(&user).copied();
        saved.unwrap_or(owncord_client::PeerSound::DEFAULT)
    }
    fn set_peer_volume(
        &self,
        session: SessionId,
        user: owncord_client::types::UserId,
        percent: u16,
        _: &mut App,
    ) {
        fixtures::here(session);
        let volume = owncord_client::types::PeerVolume::new(percent);
        self.0.peer_sounds.borrow_mut().insert(user, volume.into());
    }
    fn set_peer_muted(
        &self,
        session: SessionId,
        user: owncord_client::types::UserId,
        muted: bool,
        cx: &mut App,
    ) {
        let volume = self.peer_sound(session, user, cx).volume;
        let sound = owncord_client::PeerSound { volume, muted };
        self.0.peer_sounds.borrow_mut().insert(user, sound);
    }
    fn leave_voice(&self, session: SessionId, _: &mut App) {
        self.voice(VoiceAsk::Leave(session));
    }
    fn retry_microphone(&self, _: &mut App) {
        self.voice(VoiceAsk::Microphone);
    }
    fn set_voice_control(&self, control: VoiceControl, _: &mut App) {
        self.voice(VoiceAsk::Control(control));
    }
    fn log_out(&self, session: SessionId, _: &mut App) {
        self.0.log_outs.borrow_mut().push(session);
    }
    fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
        self.0.saved_servers.borrow().clone()
    }
    fn mark_server_read(&self, session: SessionId, _: &mut App) {
        let done = format!("read {}", session.get());
        self.0.server_calls.borrow_mut().push(done);
    }
    fn close_server(&self, session: SessionId, _: &mut App) {
        let done = format!("close {}", session.get());
        self.0.server_calls.borrow_mut().push(done);
    }
    fn remove_server(&self, session: SessionId, _: &mut App) {
        let done = format!("remove {}", session.get());
        self.0.server_calls.borrow_mut().push(done);
    }
    fn trust_certificate(
        &self,
        session: SessionId,
        pending: owncord_client::types::PendingCert,
        _: &mut App,
    ) {
        let done = format!("trust {} {}", session.get(), pending.fingerprint());
        self.0.server_calls.borrow_mut().push(done);
    }
    fn open_dm(&self, session: SessionId, user: owncord_client::types::UserId, _: &mut App) {
        self.0.message_asks.borrow_mut().push((session, user));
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
        request: SearchRequest,
        cx: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        self.0.searches.borrow_mut().push((session, request));
        let (wait, reply) = self
            .0
            .search_replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| (Duration::ZERO, Ok(fixtures::search_page(Vec::new(), None))));
        let executor = cx.background_executor().clone();
        cx.background_executor().spawn(async move {
            if !wait.is_zero() {
                executor.timer(wait).await;
            }
            reply
        })
    }
    fn jump_to_message(&self, session: SessionId, w: WindowKey, message: MessageId, _: &mut App) {
        self.0.jumps.borrow_mut().push((session, w, message));
    }
}

/// The jumps asked, in order: channel and message.
fn jumps(sent: &Sent) -> Vec<(ChannelId, MessageId)> {
    sent.jumps.borrow().iter().map(|j| (j.1.0, j.2)).collect()
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn open(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
) -> (Entity<ServerShell>, Rc<Sent>, VisualTestContext) {
    let (shell, sent, vcx, _) = open_with_models(cx, window);
    (shell, sent, vcx)
}

fn open_with_models(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
) -> (
    Entity<ServerShell>,
    Rc<Sent>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        fixtures::load(&m, session(), 12, cx);
        m
    });
    let sent = Rc::new(Sent::default());
    let (shell, vcx) = shell_window(cx, window, &models, &sent);
    (shell, sent, vcx, models)
}

fn shell_window(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
    models: &Entity<ViewModels>,
    sent: &Rc<Sent>,
) -> (Entity<ServerShell>, VisualTestContext) {
    let (m, chat) = (models.clone(), Chat(Rc::clone(sent)));
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    (shell, vcx)
}

/// The window goes to the tray and opens again, with the same models.
fn to_the_tray_and_back(
    shell: Entity<ServerShell>,
    mut vcx: VisualTestContext,
    models: &Entity<ViewModels>,
    sent: &Rc<Sent>,
) -> (Entity<ServerShell>, VisualTestContext) {
    let size = vcx.update(|w, _| w.viewport_size());
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    shell_window(&mut vcx.cx, size, models, sent)
}

fn open_channel(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<ChannelId> {
    vcx.read_entity(shell, |s, _| s.open_channel())
}

fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"))
}

fn hover(vcx: &mut VisualTestContext, name: &'static str) {
    let b = bounds(vcx, name);
    vcx.simulate_mouse_move(b.center(), None, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn row_id(n: usize) -> MessageId {
    fixtures::messages(fixtures::GENERAL, 12)[n]
        .server_id()
        .unwrap()
}

fn react(emoji: &str, action: owncord_client::types::ReactionAction) -> MessageAction {
    MessageAction::React {
        emoji: emoji.into(),
        action,
    }
}

fn pinned(n: usize) -> std::sync::Arc<owncord_client::types::MessageRow> {
    let mut r = (*fixtures::messages(fixtures::GENERAL, 12)[n]).clone();
    r.pinned = true;
    std::sync::Arc::new(r)
}

fn pins_changed(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, channel: i64, rev: u64) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::PinsChanged {
                        channel: ch(channel),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn composer_text(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string())
}

fn preedit(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, text: &str, caret: usize) {
    let composer = vcx.read_entity(shell, |s, _| s.composer().clone());
    vcx.update(|window, cx| composer.simulate_preedit(text, caret, window, cx));
}

fn commit(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, text: &str) {
    let composer = vcx.read_entity(shell, |s, _| s.composer().clone());
    vcx.update(|window, cx| composer.simulate_commit(text, window, cx));
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let b = bounds(vcx, name);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// A left press at `at`, as the platform delivers it; whether it propagated.
fn press(vcx: &mut VisualTestContext, at: gpui::Point<Pixels>) -> bool {
    let down = vcx.update(|w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            }),
            cx,
        )
    });
    vcx.update(|w, cx| {
        w.dispatch_event(
            gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                button: gpui::MouseButton::Left,
                position: at,
                modifiers: gpui::Modifiers::none(),
                click_count: 1,
            }),
            cx,
        )
    });
    vcx.run_until_parked();
    down.propagate
}

fn toast_texts(vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|_, cx| {
        owncord_ui::toast::shown(cx)
            .into_iter()
            .map(|t| t.message)
            .collect()
    })
}

/// Waits, in real time (previews arrive from the runtime's threads), until
/// `name` is drawn.
#[expect(
    clippy::disallowed_methods,
    reason = "the previews load on real runtime threads, outside the test clock"
)]
fn drawn_soon(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if vcx.debug_bounds(name).is_some() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Waits for the server to have been asked for `n` pictures.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn fetched_soon(vcx: &mut VisualTestContext, pics: &Pics, n: usize) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if pics.fetched() == n {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

fn rows(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<Vec<String>> {
    vcx.read_entity(shell, |s, cx| s.message_box().read(cx).autocomplete_rows())
}

fn thread_delta(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    threads: Vec<owncord_client::types::ThreadRow>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};
    let mut starter = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    starter.thread = threads.first().map(|t| t.id);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![
                        DeltaKind::MessageReplaced {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            row: Arc::new(starter),
                        },
                        DeltaKind::ThreadsChanged {
                            threads: threads.into_iter().map(Arc::new).collect(),
                        },
                    ],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn map_vote(following: bool) -> owncord_client::types::ThreadRow {
    owncord_client::types::ThreadRow {
        id: ch(50),
        parent: ch(fixtures::GENERAL),
        name: Arc::from("Map vote"),
        owner: None,
        starter: Some(row_id(3)),
        archived: false,
        locked: false,
        auto_archive_minutes: 1440,
        message_count: 12,
        last_message_at: Some(Arc::from("2026-12-19T10:00:00Z")),
        created_at: Arc::from("2026-12-19T09:00:00Z"),
        following: Some(following),
        post: None,
    }
}

fn thread_shown(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<ChannelId> {
    vcx.read_entity(shell, |s, cx| s.thread_panel().read(cx).thread())
}

/// The sample's channels where the viewer's `can_send` in General is
/// `general` and elsewhere `elsewhere`, and the viewer's timeout.
fn posting(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    (general, elsewhere): (bool, bool),
    timeout_until_ms: Option<i64>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MemberTimeout, Rev, UserId};
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            c.can_send = Some(if c.id == ch(fixtures::GENERAL) {
                general
            } else {
                elsewhere
            });
            Arc::new(c)
        })
        .collect();
    let timeouts = timeout_until_ms
        .map(|ms| MemberTimeout::new(UserId::new(1).unwrap(), ms))
        .into_iter()
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![
                        DeltaKind::ChannelTreeChanged { channels },
                        DeltaKind::TimeoutsChanged { timeouts },
                    ],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn threads_on(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, ServerPolicies};
    let mut policies = ServerPolicies::default();
    policies.threads = true;
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::PoliciesChanged {
                        policies: Arc::new(policies),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn message_menu(
    shell: &Entity<ServerShell>,
    vcx: &mut VisualTestContext,
    n: usize,
) -> Vec<owncord_ui::kit::MenuItem> {
    let row = fixtures::messages(fixtures::GENERAL, 12)[n].clone();
    let weak = shell.downgrade();
    vcx.read_entity(shell, |s, cx| s.message_menu(&weak, &row, cx))
}

fn pick(vcx: &mut VisualTestContext, items: &[owncord_ui::kit::MenuItem], label: &str) {
    let item = items
        .iter()
        .find(|i| i.label() == label)
        .unwrap_or_else(|| panic!("no {label:?}"));
    vcx.update(|window, cx| item.activate(window, cx));
    vcx.run_until_parked();
}

fn has(items: &[owncord_ui::kit::MenuItem], label: &str) -> bool {
    items.iter().any(|i| i.label() == label)
}

fn right_click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = bounds(vcx, name).center();
    vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn append(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    row: Arc<owncord_client::types::MessageRow>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![row],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

/// The server's own emoji become `codes`.
fn set_emoji(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    codes: &[(i64, &str)],
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, EmojiRow, Rev};
    let emoji = codes
        .iter()
        .map(|(id, code)| {
            Arc::new(EmojiRow {
                id: *id,
                shortcode: Arc::from(*code),
                url: Arc::from(""),
            })
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(session(), Rev(rev), vec![DeltaKind::EmojiChanged { emoji }]),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

/// A hit of the sample people in a sample channel.
fn hit(
    message: i64,
    channel: i64,
    name: &str,
    author: i64,
    text: &str,
) -> owncord_client::types::SearchHit {
    fixtures::search_hit(message, channel, name, author, text)
}

fn script(sent: &Rc<Sent>, wait_ms: u64, reply: Result<SearchPage, SearchFailure>) {
    sent.search_replies
        .borrow_mut()
        .push_back((Duration::from_millis(wait_ms), reply));
}

fn searches(sent: &Rc<Sent>) -> Vec<SearchRequest> {
    sent.searches
        .borrow()
        .iter()
        .map(|(_, r)| r.clone())
        .collect()
}

/// Ctrl+F, the words, Enter.
fn search_for(vcx: &mut VisualTestContext, words: &str) {
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input(words);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

fn field(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.search_text(cx))
        .to_string()
}

fn viewer(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<(usize, usize)> {
    vcx.update(|_, cx| shell.read(cx).viewer_position(cx))
}

fn apply(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    kind: owncord_client::types::DeltaKind,
) {
    use owncord_client::types::{DeltaGroup, Rev};
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
}

fn labels(items: &[owncord_ui::kit::MenuItem]) -> Vec<String> {
    items.iter().map(|i| i.label().to_owned()).collect()
}

/// Runs the entry `path` names, a submenu's entry after its parent.
fn choose(vcx: &mut VisualTestContext, items: &[owncord_ui::kit::MenuItem], path: &[&str]) {
    let (first, rest) = path.split_first().unwrap();
    let item = items.iter().find(|i| i.label() == *first);
    let item = item.unwrap_or_else(|| panic!("no {first} in {:?}", labels(items)));
    if rest.is_empty() {
        assert!(item.is_enabled(), "{first} is greyed out");
        vcx.update(|window, cx| item.activate(window, cx));
        vcx.run_until_parked();
    } else {
        choose(vcx, item.items(), rest);
    }
}

#[path = "shell/unread.rs"]
mod unread;

#[path = "shell/limits.rs"]
mod limits;

#[path = "shell/call.rs"]
mod call;

#[path = "shell/ended.rs"]
mod ended;
#[path = "shell/ended_call.rs"]
mod ended_call;

#[path = "shell/update_needed.rs"]
mod update_needed;

#[path = "shell/outcomes.rs"]
mod outcomes;

#[path = "shell/pin_cards.rs"]
mod pin_cards;
#[path = "shell/pins.rs"]
mod pins;
#[path = "shell/thread_starter.rs"]
mod thread_starter;

#[path = "shell/rows.rs"]
mod rows;

#[path = "shell/kinds.rs"]
mod kinds;

#[path = "shell/keys.rs"]
mod keys;

#[path = "shell/select.rs"]
mod select;

#[path = "shell/moderation.rs"]
mod moderation;
#[path = "shell/row_keys.rs"]
mod row_keys;
#[path = "shell/server_away.rs"]
mod server_away;
#[path = "shell/server_buttons.rs"]
mod server_buttons;

#[path = "shell/server_menu.rs"]
mod server_menu;

#[path = "shell/server_folders.rs"]
mod server_folders;

#[path = "shell/uploads.rs"]
mod uploads;

#[path = "shell/age_gate.rs"]
mod age_gate;
#[path = "shell/avatars.rs"]
mod avatars;
#[path = "shell/beside_content.rs"]
mod beside_content;
#[path = "shell/blocked.rs"]
mod blocked;
#[path = "shell/categories.rs"]
mod categories;
#[path = "shell/channel_menu.rs"]
mod channel_menu;
#[path = "shell/channel_moves.rs"]
mod channel_moves;
#[path = "shell/clips.rs"]
mod clips;
#[path = "shell/composer.rs"]
mod composer;
#[path = "shell/content.rs"]
mod content;
#[path = "shell/create_channel.rs"]
mod create_channel;
#[path = "shell/dialog_care.rs"]
mod dialog_care;
#[path = "shell/draws.rs"]
mod draws;
#[path = "shell/edit_channel.rs"]
mod edit_channel;
#[path = "shell/edit_room.rs"]
mod edit_room;
#[path = "shell/editing.rs"]
mod editing;
#[path = "shell/emoji.rs"]
mod emoji;
#[path = "shell/external.rs"]
mod external;
#[path = "shell/file_preview.rs"]
mod file_preview;
#[path = "shell/files.rs"]
mod files;
#[path = "shell/fingers.rs"]
mod fingers;
#[path = "shell/floating.rs"]
mod floating;
#[path = "shell/forward.rs"]
mod forward;
#[path = "shell/gifs.rs"]
mod gifs;
#[path = "shell/identity_ask.rs"]
mod identity_ask;
#[path = "shell/input.rs"]
mod input;
#[path = "shell/invites.rs"]
mod invites;
#[path = "shell/jumps.rs"]
mod jumps;
#[path = "shell/layout.rs"]
mod layout;
#[path = "shell/leaks.rs"]
mod leaks;
#[path = "shell/leaving.rs"]
mod leaving;
#[path = "shell/long_lists.rs"]
mod long_lists;
#[path = "shell/media.rs"]
mod media;
#[path = "shell/members.rs"]
mod members;
#[path = "shell/mentions.rs"]
mod mentions;
#[path = "shell/menus.rs"]
mod menus;
#[path = "shell/message_actions.rs"]
mod message_actions;
#[path = "shell/message_menu.rs"]
mod message_menu;
#[path = "shell/message_parts.rs"]
mod message_parts;
#[path = "shell/message_pick.rs"]
mod message_pick;
#[path = "shell/navigation.rs"]
mod navigation;
#[path = "shell/new_names.rs"]
mod new_names;
#[path = "shell/opened_focus.rs"]
mod opened_focus;
#[path = "shell/own_status.rs"]
mod own_status;
#[path = "shell/pane_box.rs"]
mod pane_box;
#[path = "shell/panels.rs"]
mod panels;
#[path = "shell/people.rs"]
mod people;
#[path = "shell/phone.rs"]
mod phone;
#[path = "shell/picker_keys.rs"]
mod picker_keys;
#[path = "shell/pics.rs"]
mod pics;
use pics::{Pics, picture, with_pictures};
#[path = "shell/pictures.rs"]
mod pictures;
#[path = "shell/polls.rs"]
mod polls;
#[path = "shell/post_tags.rs"]
mod post_tags;
#[path = "shell/posting.rs"]
mod posting;
#[path = "shell/private_channels.rs"]
mod private_channels;
#[path = "shell/recording.rs"]
mod recording;
#[path = "shell/refused.rs"]
mod refused;
#[path = "shell/reopen.rs"]
mod reopen;
#[path = "shell/search.rs"]
mod search;
#[path = "shell/search_results.rs"]
mod search_results;
#[path = "shell/search_start.rs"]
mod search_start;
#[path = "shell/shortcuts.rs"]
mod shortcuts;
#[path = "shell/slash.rs"]
mod slash;
#[path = "shell/small_windows.rs"]
mod small_windows;
#[path = "shell/stickers.rs"]
mod stickers;
#[path = "shell/thread_list.rs"]
mod thread_list;
#[path = "shell/thread_reading.rs"]
mod thread_reading;
#[path = "shell/threads.rs"]
mod threads;
#[path = "shell/under_settings.rs"]
mod under_settings;
#[path = "shell/user_bar.rs"]
mod user_bar;
#[path = "shell/videos.rs"]
mod videos;
#[path = "shell/viewer.rs"]
mod viewer;
#[path = "shell/voice.rs"]
mod voice;
#[path = "shell/voice_gate.rs"]
mod voice_gate;

#[path = "shell/voice_grant_mic.rs"]
mod voice_grant_mic;
#[path = "shell/voice_messages.rs"]
mod voice_messages;
#[path = "shell/voice_people.rs"]
mod voice_people;
#[path = "shell/welcome.rs"]
mod welcome;
#[path = "shell/youtube.rs"]
mod youtube;
