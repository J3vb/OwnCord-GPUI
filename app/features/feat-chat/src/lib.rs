//! `feat-chat` (L5): the server shell (D-598, section 10.1): top
//! bar, channel tree with voice participants, voice panel slot, the message
//! list (`owncord_ui::MessageList`) with history paging, composer, member list, user bar, DM tabs
//! and the Direct button.
//!
//! Never: imports another feature; holds business rules (they live in
//! `owncord-core` and `owncord-client`).

pub mod actions;
pub mod views;

use std::rc::Rc;

use gpui::{App, AppContext as _, Entity};
use owncord_client::channel_media::{ChannelMediaMonths, ChannelMediaPage, MediaQuery};
use owncord_client::my_uploads::StorageUsage;
use owncord_client::types::{
    ChannelId, ClientMessageId, DmRequestId, KeyChange, MessageAction, MessageId, MessageSticker,
    PendingCert, PresenceChange, ReplyTo, SavedDraft, SearchFailure, SearchPage, SearchRequest,
    SecretString, SessionId, TrustedKey, UserId, WindowKey,
};
use owncord_client::{DmError, OutboxError, PeerSound, SavedServer};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{RouteKind, ViewModels, VoiceControl};

pub use views::call::CallParts;
pub use views::call_card::CallCard;
pub use views::chat_bar::ChatBar;
pub use views::content::{BuildContent, BuildForumSettings, ContentParts, ForumSettings, Unsaved};
pub use views::gif::set_animate_gifs;
pub use views::message_box::MessageBox;
pub use views::shell::ServerShell;
pub use views::thread_panel::ThreadPanel;

/// The outbox's answer to a message the client took: it arrives a moment
/// after the send.
pub type SendAnswer = gpui::Task<Result<(), SendRejected>>;

/// Why a message was not taken for sending. The composer keeps its text, or
/// gets it back, in every case, so nothing typed is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendRejected {
    /// The session's command queue is full; trying again later can work.
    Busy,
    /// The session is gone (signed out, or switching servers).
    NoSession,
    /// The outbox holds all it can: unsent messages have to go first.
    Full,
    /// The outbox refused it for another reason.
    Refused,
}

impl From<OutboxError> for SendRejected {
    fn from(why: OutboxError) -> Self {
        match why {
            OutboxError::Full => Self::Full,
            _ => Self::Refused,
        }
    }
}

/// A change to a DM that the group screens ask for (UI-12, D-133). Every one
/// is checked by the server again; a refusal comes back as a [`DmError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DmAction {
    /// Sets (or, with `""`, clears) a group's name. Any member may.
    Rename {
        /// The group.
        channel: ChannelId,
        /// The new name, trimmed and at most 100 characters.
        name: String,
    },
    /// Adds people to a group (it keeps at most 10 members).
    AddMembers {
        /// The group.
        channel: ChannelId,
        /// The people to add.
        users: Vec<UserId>,
    },
    /// Removes a member from a group. Owner only.
    RemoveMember {
        /// The group.
        channel: ChannelId,
        /// The member.
        user: UserId,
    },
    /// Hands a group to another member. Owner only.
    TransferOwner {
        /// The group.
        channel: ChannelId,
        /// The new owner.
        user: UserId,
    },
    /// Closes a 1:1 DM, or leaves a group.
    Close {
        /// The DM.
        channel: ChannelId,
    },
}

/// What a [`ChatActions::dm_action`] answers with, on the UI thread.
pub type DmDone = Box<dyn FnOnce(Result<(), DmError>, &mut App)>;

/// What a [`ChatActions::create_group_dm`] answers with, on the UI thread:
/// the new group, or why it was not made.
pub type GroupCreated = Box<dyn FnOnce(Result<ChannelId, DmError>, &mut App)>;

/// What a [`ChatActions::accept_request`] answers with, on the UI thread: the
/// DM the request opened (already in the client's DM list), or why not.
pub type RequestAccepted = Box<dyn FnOnce(Result<ChannelId, DmError>, &mut App)>;

/// How a waiting message request is turned away (UI-12, D-136); accepting it
/// is [`ChatActions::accept_request`], which answers a DM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dismissal {
    /// Drops the request; the sender cannot tell.
    Ignore,
    /// Deletes the request (the same for the server; the held message
    /// stays).
    Delete,
    /// Blocks the sender and drops the request.
    Block,
}

/// What the shell asks of the client. The app implements it over
/// `ClientHandle`; tests over fakes.
pub trait ChatActions: 'static {
    /// Whether menus offer to copy ids (Settings > Advanced).
    fn developer_mode(&self) -> bool {
        false
    }

    /// Sends `text` to `channel` (a local echo appears through the deltas).
    /// The caller checks length and emptiness first (`owncord-proto`'s
    /// `MAX_MESSAGE_CHARS`); `Err` means the message was not queued.
    ///
    /// # Errors
    ///
    /// [`SendRejected`] when the message was not queued.
    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected>;

    /// Sends `text` to `channel` as a reply to `to` (the reply bar); as
    /// [`ChatActions::send_message`] otherwise.
    ///
    /// # Errors
    ///
    /// [`SendRejected`] when the message was not queued.
    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        cx: &mut App,
    ) -> Result<SendAnswer, SendRejected>;

    /// Sends `sticker` to `channel`, as a reply to `to` when there is one;
    /// as [`ChatActions::send_message`] otherwise.
    ///
    /// # Errors
    ///
    /// [`SendRejected`] when the message was not queued.
    fn send_sticker(
        &self,
        _session: SessionId,
        _channel: ChannelId,
        _sticker: MessageSticker,
        _to: Option<ReplyTo>,
        _cx: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        Err(SendRejected::Refused)
    }

    /// Sends the message `id`, which failed, again: the same message, so a
    /// server that did get it answers without storing it twice.
    fn retry_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App);

    /// Drops the message `id`, which failed.
    fn discard_message(&self, session: SessionId, id: ClientMessageId, cx: &mut App);

    /// Keeps `draft` as the text left in the message box of `channel`, also
    /// across a restart; an empty one drops it.
    fn keep_draft(&self, session: SessionId, channel: ChannelId, draft: SavedDraft, cx: &mut App);

    /// The viewer changed the text they write in `channel`: the others see
    /// them typing. Called per change; the client spaces the signals.
    fn typing(&self, session: SessionId, channel: ChannelId, cx: &mut App);

    /// Reads the message requests again after a read that failed.
    fn read_requests(&self, session: SessionId, cx: &mut App);
    /// Marks `channels` as read without opening them (Mark as Read).
    fn mark_read(&self, session: SessionId, channels: Vec<ChannelId>, cx: &mut App);

    /// Edits, deletes, reacts to or pins `message` in `channel`. A reaction
    /// shows at once; the rest follows the server's broadcast. A refusal
    /// leaves the row as the server has it. The task answers how it ended,
    /// `None` when the session is gone; dropping it cancels nothing.
    fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>>;

    /// Opens the window on `overlay` that reports `row` to the server's
    /// moderators.
    fn report_message(
        &self,
        _overlay: &Entity<owncord_ui::OverlayHost>,
        _session: SessionId,
        _row: &owncord_client::types::MessageRow,
        _window: &mut gpui::Window,
        _cx: &mut App,
    ) {
    }

    /// Opens the window on `overlay` that deletes the newest messages of
    /// `channel`, called `name`.
    fn purge_messages(
        &self,
        _overlay: &Entity<owncord_ui::OverlayHost>,
        _session: SessionId,
        _channel: ChannelId,
        _name: gpui::SharedString,
        _window: &mut gpui::Window,
        _cx: &mut App,
    ) {
    }

    /// Reads the pinned messages of `channel`, most recently pinned first
    /// (the pins panel, UI-29). `None` when the read failed.
    fn load_pins(
        &self,
        session: SessionId,
        channel: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>>;

    /// Reads a page of `channel`'s threads (the thread list, UI-80). `None`
    /// when the read failed.
    fn load_threads(
        &self,
        session: SessionId,
        channel: ChannelId,
        query: owncord_client::types::ThreadQuery,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ThreadPage>>;

    /// Reads a page of the files posted in `channel` (UI-98). `None` when the
    /// read failed.
    fn load_media(
        &self,
        _session: SessionId,
        _channel: ChannelId,
        _query: MediaQuery,
        _cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaPage>> {
        gpui::Task::ready(None)
    }

    /// Reads how many of those files each month holds.
    fn load_media_months(
        &self,
        _session: SessionId,
        _channel: ChannelId,
        _query: MediaQuery,
        _cx: &mut App,
    ) -> gpui::Task<Option<ChannelMediaMonths>> {
        gpui::Task::ready(None)
    }

    /// Reads what the viewer's own files take on the server.
    fn load_storage(&self, _session: SessionId, _cx: &mut App) -> gpui::Task<Option<StorageUsage>> {
        gpui::Task::ready(None)
    }

    /// Reads `message` of `channel` alone (the starter of a thread whose
    /// channel does not have it loaded). `None` when it is not there or the
    /// read failed.
    fn load_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        cx: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>>;

    /// Reads `thread` alone when it is not among the known ones (a search
    /// hit in an old thread). `Found` when it is known now; the thread
    /// itself arrives through the deltas, which can be after the answer.
    fn load_thread(
        &self,
        session: SessionId,
        thread: ChannelId,
        cx: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding>;

    /// Creates, changes, deletes or follows a thread (UI-31). The thread
    /// itself arrives through the deltas; `None` when it was not sent.
    fn thread_action(
        &self,
        session: SessionId,
        action: owncord_client::types::ThreadAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>>;

    /// Posts, votes on or ends a poll (UI-99). The poll and its counts
    /// arrive through the deltas; `None` when it was not sent.
    fn poll_action(
        &self,
        session: SessionId,
        action: owncord_client::types::PollAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>>;

    /// One step of forwarding a message (UI-101). The copy arrives as a
    /// message; `None` when it was not sent.
    fn forward(
        &self,
        session: SessionId,
        action: owncord_client::types::ForwardAction,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>>;

    /// An id for a message the caller posts itself and may post again.
    fn new_message_id(
        &self,
        session: SessionId,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ClientMessageId>>;

    /// Pins or unpins a channel or DM in the viewer's sidebar (D-370). The
    /// new list arrives through the deltas; `None` when it was not sent.
    fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
        cx: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>>;

    /// The viewer agrees to view age-restricted `channel`, or takes that
    /// back (UI-112). The channel opens or closes through the deltas once
    /// the server has the choice.
    fn set_age_consent(
        &self,
        _session: SessionId,
        _channel: ChannelId,
        _agreed: bool,
        _cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        gpui::Task::ready(Err(owncord_client::ChannelError::Failed))
    }

    /// Changes the server's channels or categories (UI-111). What came of it
    /// arrives through the deltas.
    fn manage_channels(
        &self,
        _session: SessionId,
        _op: owncord_client::types::ChannelOp,
        _cx: &mut App,
    ) -> gpui::Task<Result<(), owncord_client::ChannelError>> {
        gpui::Task::ready(Err(owncord_client::ChannelError::Failed))
    }

    /// Reads, makes or ends the server's invite links (UI-108).
    fn invites(
        &self,
        _session: SessionId,
        _call: owncord_client::invites::InviteCall,
        _cx: &mut App,
    ) -> gpui::Task<
        Result<Vec<owncord_client::invites::Invite>, owncord_client::moderation::ModerationError>,
    > {
        let failed = owncord_client::moderation::ModerationError::Failed;
        gpui::Task::ready(Err(failed))
    }

    /// Reads who reacted to `message` with `emoji`, oldest first, at most
    /// 100 (the reaction tooltip, UI-27). `None` when the read failed.
    fn load_reaction_users(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: owncord_client::types::MessageId,
        emoji: &str,
        cx: &mut App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>>;

    /// Reads one page of older history into `window` (the reader nears its
    /// oldest row).
    fn load_older(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// Reads one page of newer history into a `window` detached from the
    /// live tail.
    fn load_newer(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// The reader reached the live edge of `window`: loaded history may go.
    fn release_history(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// Shows the newest messages of `window`, whose rows are deep in
    /// history (Jump to Present).
    fn jump_to_present(&self, session: SessionId, window: WindowKey, cx: &mut App);

    /// The reader saw `channel` up to `message` without reaching its end:
    /// it is read that far.
    fn mark_seen(&self, session: SessionId, channel: ChannelId, message: MessageId, cx: &mut App);

    /// Makes `change` to the viewer's own status, on every server, and to the
    /// custom status line in `session`. The viewer's member row shows the
    /// status at once (UI-14).
    fn set_presence(&self, session: SessionId, change: PresenceChange, cx: &mut App);

    /// Retry now (the offline banner): a session waiting to reconnect dials
    /// at once.
    fn retry_now(&self, session: SessionId, cx: &mut App);

    /// Joins voice channel `channel` of `session` (a click on its row in
    /// the channel tree); a call held anywhere is left first.
    fn join_voice(&self, session: SessionId, channel: ChannelId, cx: &mut App);

    /// Joins the call of the DM `channel`, and stops its ring here.
    fn answer_call(&self, session: SessionId, channel: ChannelId, cx: &mut App) {
        self.join_voice(session, channel, cx);
    }

    /// Tries the microphone of the call once more, while none works.
    fn retry_microphone(&self, _cx: &mut App) {}

    /// The same, with the user's camera on as soon as they are in the call.
    fn answer_call_with_video(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// [`ChatActions::join_voice`] with the channel's password (UI-59);
    /// returns whether the join was sent. A refusal reaches
    /// `VoiceCall::join_refused`.
    fn join_voice_with_password(
        &self,
        _session: SessionId,
        _channel: ChannelId,
        _password: SecretString,
        _cx: &mut App,
    ) -> bool {
        false
    }

    /// Takes back such a join before it is answered; a call held meanwhile
    /// goes on.
    fn cancel_voice_join(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// The user said yes to `VoiceCall::identity_ask`: their key is kept in
    /// a file from now on, and the join that waits goes on. The answer
    /// reaches `VoiceCall::identity_answered`.
    fn keep_identity_key(&self, _cx: &mut App) {}

    /// How this device plays `user` in calls on `session`'s server.
    fn peer_sound(&self, _session: SessionId, _user: UserId, _cx: &App) -> PeerSound {
        PeerSound::DEFAULT
    }

    /// Sets `user`'s volume in percent, which also ends their mute here.
    fn set_peer_volume(&self, _session: SessionId, _user: UserId, _percent: u16, _cx: &mut App) {}

    /// Mutes `user` on this device only, or ends that.
    fn set_peer_muted(&self, _session: SessionId, _user: UserId, _muted: bool, _cx: &mut App) {}

    /// The keys trusted for `user` on `session`'s server, newest first;
    /// `None` when they cannot be read.
    fn trusted_keys(
        &self,
        _session: SessionId,
        _user: UserId,
        _cx: &App,
    ) -> Option<Vec<TrustedKey>> {
        None
    }

    /// Trusts exactly `key` for `user`, whose number was shown.
    fn confirm_key(
        &self,
        _session: SessionId,
        _user: UserId,
        _key: &str,
        _cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        gpui::Task::ready(KeyChange::Failed)
    }

    /// Forgets an older key of `user`.
    fn forget_key(
        &self,
        _session: SessionId,
        _user: UserId,
        _key: &str,
        _cx: &mut App,
    ) -> gpui::Task<KeyChange> {
        gpui::Task::ready(KeyChange::Failed)
    }

    /// Does not pick up the call that rings in the DM `channel`.
    fn decline_call(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// Calls the DM `channel`: joins its call and rings the others.
    fn start_call(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// The same, with the user's camera on as soon as they are in the call.
    fn start_video_call(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// Opens (or creates) the DM with `user`, shows it and starts its call,
    /// or joins the one that runs.
    fn call_person(&self, _session: SessionId, _user: UserId, _cx: &mut App) {}

    /// Rings the others of the DM `channel` again; the user is in its call.
    fn ring_call(&self, _session: SessionId, _channel: ChannelId, _cx: &mut App) {}

    /// Changes somebody's place or sound in a voice channel, or its status
    /// line. What it changes arrives through the deltas.
    fn voice_action(
        &self,
        _session: SessionId,
        _action: owncord_client::types::CallAction,
        _cx: &mut App,
    ) {
    }

    /// Leaves the call of `session` (the voice panel's leave button), or
    /// gives up a join still waiting for the server.
    fn leave_voice(&self, session: SessionId, cx: &mut App);

    /// The user's own mute or deafen (the user bar, UI-14), in and out of a
    /// call; it holds for every later call.
    fn set_voice_control(&self, control: VoiceControl, cx: &mut App);

    /// Logs out of `session` after the user confirmed (UI-17): the session
    /// ends, and this account's saved password and Auto connect on this
    /// PC are forgotten. The shell returns to sign-in when the session's
    /// end arrives.
    fn log_out(&self, session: SessionId, cx: &mut App);

    /// The saved servers, as the sign-in screen lists them.
    fn saved_servers(&self) -> Vec<SavedServer>;

    /// Marks every channel of `session` as read; its DMs stay as they are.
    fn mark_server_read(&self, session: SessionId, cx: &mut App);

    /// Closes `session` and keeps everything saved, its sign-in included.
    /// The shell returns to sign-in when the session's end arrives.
    fn close_server(&self, session: SessionId, cx: &mut App);

    /// Removes the server of `session` from this app after the user
    /// confirmed; nothing on the server changes.
    fn remove_server(&self, session: SessionId, cx: &mut App);

    /// Trusts the changed certificate `pending` the user accepted, and lets
    /// `session`, which waits for that answer, connect again.
    fn trust_certificate(&self, session: SessionId, pending: PendingCert, cx: &mut App);

    /// Opens (or creates) the 1:1 DM with `user` in `session` (a person's
    /// "Message" button in the Direct panel, UI-12). The answer is not
    /// returned: when the client has the DM, the implementation shows its
    /// popup (`Navigator::open_dm_popup`) on the UI thread. A refusal is
    /// logged and shows nothing.
    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App);

    /// Does `action` to a DM of `session` and calls `done` on the UI thread
    /// with the outcome (once, also when the session is gone). The DM list
    /// follows through the deltas, not through this answer: `done` is for
    /// the dialog that asked, which shows a refusal in place.
    fn dm_action(&self, session: SessionId, action: DmAction, done: DmDone, cx: &mut App);

    /// Creates a group DM of the viewer and `recipients` (2 to 9 others) in
    /// `session`, `name` being `""` or a trimmed, space-collapsed line of at
    /// most 100 characters, and calls `done` on the UI thread (once, also
    /// when the session is gone) with the new group once the client's DM
    /// list holds it, or the refusal. Unlike [`ChatActions::dm_action`] it
    /// answers a channel, and unlike [`ChatActions::open_dm`] it leaves
    /// showing the group to the caller: the picker that asked is the one that
    /// knows whether the viewer is still on `session`.
    fn create_group_dm(
        &self,
        session: SessionId,
        recipients: Vec<UserId>,
        name: String,
        done: GroupCreated,
        cx: &mut App,
    );

    /// Accepts the waiting message request `request` of `session` (the
    /// Requests tab's Accept) and calls `done` on the UI thread (once, also
    /// when the session is gone) with the DM it opened, which the client's
    /// DM list already holds, or the refusal (`DmError::Stale` when the
    /// request is no longer waiting). Like [`ChatActions::create_group_dm`]
    /// it leaves showing the DM to the caller, which knows whether the
    /// viewer is still on `session` and whether the window is narrow.
    fn accept_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        done: RequestAccepted,
        cx: &mut App,
    );

    /// Ignores, deletes or blocks the waiting message request `request` of
    /// `session` and calls `done` on the UI thread (once, also when the
    /// session is gone) with the outcome. The request list follows through
    /// the deltas, not through this answer.
    fn dismiss_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        how: Dismissal,
        done: DmDone,
        cx: &mut App,
    );

    /// Runs one page of a message search in `session` (UI-32). The task
    /// resolves with the page or why it failed; dropping it gives the
    /// request up. The shell drops replies of searches it has replaced.
    fn search(
        &self,
        session: SessionId,
        request: SearchRequest,
        cx: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>>;

    /// Shows `window` around `message` (a search hit); the shell opens the
    /// channel first. The message list flashes it when it arrives.
    fn jump_to_message(
        &self,
        session: SessionId,
        window: WindowKey,
        message: MessageId,
        cx: &mut App,
    );
}

/// Registers the server shell as the `Server` destination, showing calls
/// with `call`.
pub fn register(
    registry: &mut DestinationRegistry,
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    call: Option<CallParts>,
    cx: &mut App,
) {
    register_with_content(registry, models, chat, call, ContentParts::default(), cx);
}

/// As [`register`], showing `content` in place of the chat where it applies.
pub fn register_with_content(
    registry: &mut DestinationRegistry,
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    call: Option<CallParts>,
    content: ContentParts,
    cx: &mut App,
) {
    actions::bind_keys(cx);
    registry.register(RouteKind::Server, move |window, cx| {
        let (models, chat, call) = (models.clone(), Rc::clone(&chat), call.clone());
        let content = content.clone();
        cx.new(|cx| {
            let shell =
                ServerShell::new(models, chat, window, cx).with_content(content, window, cx);
            match call {
                Some(parts) => shell.with_call(parts, window, cx),
                None => shell,
            }
        })
        .into()
    });
}
