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
use owncord_client::types::{
    CallStatus, ChannelId, ClientMessageId, MessageAction, MessageId, ReplyTo, SEARCH_PAGE,
    SearchFailure, SearchPage, SearchRequest, SearchSort, SessionId, UserStatus, WindowKey,
};
use owncord_viewmodel::{TimeZone, ViewModels, VoiceControl, fixtures};

thread_local! {
    /// Developer mode, off as each test starts (each runs on its own thread).
    static DEVELOPER_MODE: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct Sent(
    RefCell<Vec<(SessionId, ChannelId, String)>>,
    Cell<Option<SendRejected>>,
    /// Paging asks, in order: ("older" | "newer" | "release", channel).
    RefCell<Vec<(&'static str, ChannelId)>>,
    /// Status changes, in order.
    RefCell<Vec<(Option<UserStatus>, Option<String>)>>,
    /// Retry now presses, by session.
    RefCell<Vec<SessionId>>,
    /// Voice asks, in order: joins, leaves and controls.
    RefCell<Vec<VoiceAsk>>,
    /// Log outs, by session.
    RefCell<Vec<SessionId>>,
    /// Message actions, in order.
    RefCell<Vec<(ChannelId, MessageId, MessageAction)>>,
    /// "Message" asks: (session, user).
    RefCell<Vec<(SessionId, owncord_client::types::UserId)>>,
    /// Replies sent, in order.
    RefCell<Vec<(ChannelId, String, ReplyTo)>>,
    /// The pins the server has, and how many times they were read.
    RefCell<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>,
    Cell<usize>,
    /// Who reacted, served for any emoji, and the reads: (message, emoji).
    RefCell<Vec<owncord_client::types::ReactionUser>>,
    RefCell<Vec<(MessageId, String)>>,
    /// Thread actions, in order, and the answer to give (`None`: done).
    RefCell<Vec<owncord_client::types::ThreadAction>>,
    Cell<Option<owncord_client::types::ActionOutcome>>,
    /// Typing signals asked for, in order.
    RefCell<Vec<ChannelId>>,
    /// Searches asked, in order.
    RefCell<Vec<(SessionId, SearchRequest)>>,
    /// The replies to come, one per search: how long it takes, and what.
    RefCell<VecDeque<(Duration, Result<SearchPage, SearchFailure>)>>,
    /// Jumps asked, in order.
    RefCell<Vec<(SessionId, WindowKey, MessageId)>>,
    /// Retry and Delete presses on failed messages, in order.
    RefCell<Vec<(&'static str, ClientMessageId)>>,
    /// Drafts handed over to keep, in order.
    RefCell<Vec<(ChannelId, owncord_client::types::SavedDraft)>>,
    /// Marks as read, in order.
    RefCell<Vec<Vec<ChannelId>>>,
    /// Joins with a password, in order.
    RefCell<Vec<(ChannelId, String)>>,
    /// How the people whose volume was changed play.
    RefCell<HashMap<owncord_client::types::UserId, owncord_client::PeerSound>>,
    /// Sessions closed, removed or read, and certificates trusted, in order.
    RefCell<Vec<String>>,
    /// The saved servers.
    RefCell<Vec<owncord_client::SavedServer>>,
    /// Sidebar pins asked, in order, and the answer to give.
    RefCell<Vec<(ChannelId, bool)>>,
    Cell<Option<owncord_client::types::ActionOutcome>>,
    /// Conversations read as far as they were seen, in order.
    RefCell<Vec<(ChannelId, MessageId)>>,
    /// Threads read alone, in order, and how such a read ends.
    RefCell<Vec<ChannelId>>,
    Cell<Option<owncord_client::types::JumpLanding>>,
    /// The outbox's refusal of a queued message, if any.
    Cell<Option<SendRejected>>,
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VoiceAsk {
    Join(SessionId, ChannelId),
    Leave(SessionId),
    Control(VoiceControl),
}

struct Chat(Rc<Sent>);

impl ChatActions for Chat {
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
        if let Some(rejected) = self.0.1.get() {
            return Err(rejected);
        }
        self.0.0.borrow_mut().push((session, channel, text));
        Ok(SendAnswer::ready(self.0.32.get().map_or(Ok(()), Err)))
    }
    fn send_reply(
        &self,
        _: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        self.0.9.borrow_mut().push((channel, text, to));
        Ok(SendAnswer::ready(Ok(())))
    }
    fn retry_message(&self, _: SessionId, id: ClientMessageId, _: &mut App) {
        self.0.20.borrow_mut().push(("retry", id));
    }
    fn discard_message(&self, _: SessionId, id: ClientMessageId, _: &mut App) {
        self.0.20.borrow_mut().push(("delete", id));
    }
    fn keep_draft(
        &self,
        _: SessionId,
        channel: ChannelId,
        draft: owncord_client::types::SavedDraft,
        _: &mut App,
    ) {
        self.0.21.borrow_mut().push((channel, draft));
    }
    fn mark_read(&self, _: SessionId, channels: Vec<ChannelId>, _: &mut App) {
        self.0.22.borrow_mut().push(channels);
    }
    fn typing(&self, _: SessionId, channel: ChannelId, _: &mut App) {
        self.0.16.borrow_mut().push(channel);
    }
    fn thread_action(
        &self,
        _: SessionId,
        action: owncord_client::types::ThreadAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        self.0.14.borrow_mut().push(action);
        let outcome = self.0.15.get();
        gpui::Task::ready(Some(
            outcome.unwrap_or(owncord_client::types::ActionOutcome::Done),
        ))
    }
    fn set_sidebar_pin(
        &self,
        _: SessionId,
        channel: ChannelId,
        pinned: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        self.0.27.borrow_mut().push((channel, pinned));
        gpui::Task::ready(self.0.28.get())
    }
    fn load_reaction_users(
        &self,
        _: SessionId,
        _: ChannelId,
        message: MessageId,
        emoji: &str,
        _: &mut App,
    ) -> gpui::Task<Option<Vec<owncord_client::types::ReactionUser>>> {
        self.0.13.borrow_mut().push((message, emoji.to_owned()));
        gpui::Task::ready(Some(self.0.12.borrow().clone()))
    }
    fn load_thread(
        &self,
        _: SessionId,
        thread: ChannelId,
        _: &mut App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        self.0.30.borrow_mut().push(thread);
        gpui::Task::ready(
            self.0
                .31
                .get()
                .unwrap_or(owncord_client::types::JumpLanding::Failed),
        )
    }
    fn load_message(
        &self,
        _: SessionId,
        _: ChannelId,
        message: MessageId,
        _: &mut App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        let found = self
            .0
            .10
            .borrow()
            .iter()
            .find(|r| r.server_id() == Some(message))
            .cloned();
        gpui::Task::ready(found)
    }
    fn load_pins(
        &self,
        _: SessionId,
        _: ChannelId,
        _: &mut App,
    ) -> gpui::Task<Option<Vec<std::sync::Arc<owncord_client::types::MessageRow>>>> {
        self.0.11.set(self.0.11.get() + 1);
        gpui::Task::ready(Some(self.0.10.borrow().clone()))
    }
    fn read_requests(&self, _: SessionId, _: &mut App) {}
    fn message_action(
        &self,
        _: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        self.0.7.borrow_mut().push((channel, message, action));
        gpui::Task::ready(Some(
            self.0
                .15
                .get()
                .unwrap_or(owncord_client::types::ActionOutcome::Done),
        ))
    }
    fn load_older(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("older", w.0));
    }
    fn load_newer(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("newer", w.0));
    }
    fn release_history(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("release", w.0));
    }
    fn jump_to_present(&self, _: SessionId, w: WindowKey, _: &mut App) {
        self.0.2.borrow_mut().push(("present", w.0));
    }
    fn mark_seen(&self, _: SessionId, channel: ChannelId, message: MessageId, _: &mut App) {
        self.0.29.borrow_mut().push((channel, message));
    }
    fn set_presence(
        &self,
        _: SessionId,
        status: Option<UserStatus>,
        custom: Option<String>,
        _: &mut App,
    ) {
        self.0.3.borrow_mut().push((status, custom));
    }
    fn retry_now(&self, session: SessionId, _: &mut App) {
        self.0.4.borrow_mut().push(session);
    }
    fn join_voice(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        self.0.5.borrow_mut().push(VoiceAsk::Join(session, channel));
    }
    fn join_voice_with_password(
        &self,
        _: SessionId,
        channel: ChannelId,
        password: owncord_client::types::SecretString,
        _: &mut App,
    ) -> bool {
        use owncord_client::types::ExposeSecret as _;
        let password = password.expose_secret().to_owned();
        self.0.23.borrow_mut().push((channel, password));
        true
    }
    fn peer_sound(
        &self,
        _: SessionId,
        user: owncord_client::types::UserId,
        _: &App,
    ) -> owncord_client::PeerSound {
        let saved = self.0.24.borrow().get(&user).copied();
        saved.unwrap_or(owncord_client::PeerSound::DEFAULT)
    }
    fn set_peer_volume(
        &self,
        _: SessionId,
        user: owncord_client::types::UserId,
        percent: u16,
        _: &mut App,
    ) {
        let volume = owncord_client::types::PeerVolume::new(percent);
        self.0.24.borrow_mut().insert(user, volume.into());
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
        self.0.24.borrow_mut().insert(user, sound);
    }
    fn leave_voice(&self, session: SessionId, _: &mut App) {
        self.0.5.borrow_mut().push(VoiceAsk::Leave(session));
    }
    fn set_voice_control(&self, control: VoiceControl, _: &mut App) {
        self.0.5.borrow_mut().push(VoiceAsk::Control(control));
    }
    fn log_out(&self, session: SessionId, _: &mut App) {
        self.0.6.borrow_mut().push(session);
    }
    fn saved_servers(&self) -> Vec<owncord_client::SavedServer> {
        self.0.26.borrow().clone()
    }
    fn mark_server_read(&self, session: SessionId, _: &mut App) {
        let done = format!("read {}", session.get());
        self.0.25.borrow_mut().push(done);
    }
    fn close_server(&self, session: SessionId, _: &mut App) {
        let done = format!("close {}", session.get());
        self.0.25.borrow_mut().push(done);
    }
    fn remove_server(&self, session: SessionId, _: &mut App) {
        let done = format!("remove {}", session.get());
        self.0.25.borrow_mut().push(done);
    }
    fn trust_certificate(
        &self,
        session: SessionId,
        pending: owncord_client::types::PendingCert,
        _: &mut App,
    ) {
        let done = format!("trust {} {}", session.get(), pending.fingerprint());
        self.0.25.borrow_mut().push(done);
    }
    fn open_dm(&self, session: SessionId, user: owncord_client::types::UserId, _: &mut App) {
        self.0.8.borrow_mut().push((session, user));
    }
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
        session: SessionId,
        request: SearchRequest,
        cx: &mut App,
    ) -> gpui::Task<Result<SearchPage, SearchFailure>> {
        self.0.17.borrow_mut().push((session, request));
        let (wait, reply) = self
            .0
            .18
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
        self.0.19.borrow_mut().push((session, w, message));
    }
}

/// The jumps asked, in order: channel and message.
fn jumps(sent: &Sent) -> Vec<(ChannelId, MessageId)> {
    sent.19.borrow().iter().map(|j| (j.1.0, j.2)).collect()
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
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), 12, cx);
        m
    });
    let sent = Rc::new(Sent::default());
    let chat = Chat(Rc::clone(&sent));
    let m = models.clone();
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    (shell, sent, vcx, models)
}

/// A message the client did not queue (full command queue) stays in the
/// composer, and goes out with the next Enter once the queue has room.
#[gpui::test]
fn a_rejected_send_keeps_the_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.1.set(Some(SendRejected::Busy));
    vcx.simulate_input("你好 world");
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "你好 world");

    sent.1.set(None);
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "你好 world".to_owned())]
    );
}

/// The outbox answers after the box has emptied: what it did not take comes
/// back, with the reason.
#[gpui::test]
fn a_message_the_outbox_did_not_take_comes_back(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.32.set(Some(SendRejected::Full));
    vcx.simulate_input("keep me");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "keep me");
    assert!(vcx.debug_bounds("composer-refused").is_some());
}

#[gpui::test]
fn refused_messages_come_back_in_the_order_sent_without_typing(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.32.set(Some(SendRejected::Full));
    // Two sends, neither answered yet.
    for text in ["one", "two"] {
        vcx.update(|window, cx| shell.read(cx).composer().clone().insert(text, window, cx));
        vcx.update(|window, cx| {
            window.dispatch_keystroke(gpui::Keystroke::parse("enter").unwrap(), cx);
        });
    }
    let typed = sent.16.borrow().len();
    vcx.run_until_parked();
    assert_eq!(sent.0.borrow().len(), 2);
    let kept = vcx.update(|_, cx| shell.read(cx).composer().value(cx).to_string());
    assert_eq!(kept, "one\ntwo");
    assert_eq!(sent.16.borrow().len(), typed, "text put back is not typing");
}

fn open_channel(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<ChannelId> {
    vcx.read_entity(shell, |s, _| s.open_channel())
}

#[gpui::test]
fn the_keyboard_path_sends_and_moves_between_channels(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // A fresh session opens its first text channel with the composer focused.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));

    vcx.simulate_input("hello there");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "hello there".to_owned())]
    );
    let empty = vcx.update(|_, cx| shell.read(cx).composer().value(cx).is_empty());
    assert!(empty, "the composer clears after sending");
    // An empty composer sends nothing.
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().len(), 1);

    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.simulate_keystrokes("alt-up alt-up");
    // Before the first text channel comes the last one; voice is skipped.
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(4)));

    // Focus follows the channel: typing goes to the new composer.
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().last().map(|s| s.1), Some(ch(4)));
}

/// Each change the viewer makes to the text tells the client they type;
/// sending, switching channels and a draft that comes back do not.
#[gpui::test]
fn only_the_viewers_own_changes_say_they_type(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("ab");
    assert_eq!(sent.16.borrow().as_slice(), [ch(1), ch(1)]);
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.16.borrow().len(), 2, "sending is not typing");

    vcx.simulate_input("c");
    vcx.simulate_keystrokes("alt-down");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "c", "the draft came back");
    assert_eq!(sent.16.borrow().as_slice(), [ch(1), ch(1), ch(1)]);

    let kept = |sent: &Sent| {
        let all = sent.21.borrow();
        all.last().map(|(c, d)| (*c, d.text.clone()))
    };
    assert_eq!(sent.21.borrow().len(), 4, "a, ab, sent, c");
    assert_eq!(kept(&sent), Some((ch(1), "c".into())), "a switch keeps it");
    vcx.simulate_keystrokes("backspace");
    assert_eq!(kept(&sent), Some((ch(1), String::new())));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    assert_eq!(sent.16.borrow().len(), 3, "an emptied box is not typing");
}

fn bounds(vcx: &mut VisualTestContext, name: &'static str) -> Bounds<Pixels> {
    vcx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} was not drawn"))
}

fn check_layout(cx: &mut TestAppContext, w: f32, h: f32) {
    let (_, _, mut vcx) = open(cx, size(px(w), px(h)));
    vcx.run_until_parked();
    let wide = w >= 1280.;
    let narrow = w < 900.;
    let (w, h) = (px(w), px(h));
    let gap = px(8.);
    let top = bounds(&mut vcx, "top-bar");
    let main = bounds(&mut vcx, "main-pane");
    let user = bounds(&mut vcx, "user-bar");
    let composer = bounds(&mut vcx, "composer");

    // One top bar across the window, 40 px high.
    assert_eq!(
        (top.origin.y, top.size.width, top.size.height),
        (px(0.), w, px(40.))
    );
    // Sidebar | main | members, each a card with 8 px gaps; below 1280 px
    // the member list leaves the layout, below 900 px the sidebar too
    // (UI-10).
    if narrow {
        assert!(vcx.debug_bounds("sidebar").is_none());
        bounds(&mut vcx, "sidebar-menu");
        assert_eq!(main.origin.x, gap);
        assert_eq!(
            bounds(&mut vcx, "search").size.width,
            px(28.),
            "search is an icon"
        );
    } else {
        let sidebar = bounds(&mut vcx, "sidebar");
        let voice = bounds(&mut vcx, "voice-panel-slot");
        assert_eq!((sidebar.origin.x, sidebar.size.width), (gap, px(240.)));
        assert_eq!(sidebar.origin.y, top.bottom());
        assert_eq!(main.origin.x, sidebar.right() + gap);
        assert_eq!(main.size.height, sidebar.size.height);
        // The voice panel slot is the bottom of the sidebar.
        assert!(voice.bottom() <= sidebar.bottom() && voice.origin.y >= sidebar.origin.y);
        assert!(vcx.debug_bounds("sidebar-menu").is_none());
    }
    if wide {
        let members = bounds(&mut vcx, "member-list");
        assert_eq!(members.origin.x, main.right() + gap);
        assert_eq!((members.right(), members.size.width), (w - gap, px(240.)));
    } else {
        assert!(vcx.debug_bounds("member-list").is_none());
        assert_eq!(main.right(), w - gap);
    }
    assert!(main.size.width > px(300.), "main pane keeps room: {main:?}");
    // The composer sits at the bottom of the main pane.
    assert!(main.contains(&composer.origin) && composer.bottom() <= main.bottom());
    // Bottom bar: the user bar at the left.
    assert_eq!((user.origin.x, user.size.width), (gap, px(240.)));
    assert_eq!(user.bottom(), h - gap);
    assert!(user.origin.y >= main.bottom());
    // The Direct button sits to the right of the user bar (UI-12).
    let direct = bounds(&mut vcx, "direct-button");
    assert!(direct.origin.x >= user.right() && direct.bottom() <= h - gap + px(1.));
}

#[gpui::test]
fn layout_at_1920_by_1080(cx: &mut TestAppContext) {
    check_layout(cx, 1920., 1080.);
}

#[gpui::test]
fn layout_at_1280_by_720(cx: &mut TestAppContext) {
    check_layout(cx, 1280., 720.);
}

#[gpui::test]
fn layout_at_940_by_600(cx: &mut TestAppContext) {
    check_layout(cx, 940., 600.);
}

#[gpui::test]
fn layout_at_640_by_480(cx: &mut TestAppContext) {
    check_layout(cx, 640., 480.);
}

/// UI-10: in folded layouts the member toggle opens the list over the
/// chat, the menu button opens the channels, and Escape closes either;
/// picking a channel closes the channel overlay.
#[gpui::test]
fn folded_panels_open_as_overlays(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(640.), px(480.)));
    let menu = bounds(&mut vcx, "sidebar-menu");
    vcx.simulate_click(menu.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let overlay = bounds(&mut vcx, "sidebar-overlay");
    let main = bounds(&mut vcx, "main-pane");
    assert!(main.contains(&overlay.center()), "drawn over the chat");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("sidebar-overlay").is_none());
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));

    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    let members = bounds(&mut vcx, "member-overlay");
    assert_eq!(members.right(), px(640. - 8.));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_none());

    // Widening with the list open docks it.
    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    vcx.simulate_resize(size(px(1400.), px(800.)));
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_none());
    bounds(&mut vcx, "member-list");
}

/// A large server draws only the member rows in view, and scrolling draws
/// the next ones.
#[gpui::test]
fn a_large_member_list_builds_only_the_rows_in_view(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    vcx.update(|_, cx| fixtures::crowd(&models, session(), 2000, 0, cx));
    vcx.run_until_parked();
    // 2,000 members and their headers.
    let drawn = |vcx: &mut VisualTestContext| -> Vec<usize> {
        (0..2010)
            .filter(|n| {
                let name = Box::leak(format!("member-slot-{n}").into_boxed_str());
                vcx.debug_bounds(name).is_some()
            })
            .collect()
    };
    let first = drawn(&mut vcx);
    assert!(first.first() == Some(&0) && first.len() < 40, "{first:?}");

    let at = bounds(&mut vcx, "member-rows").center();
    // Rows are measured as they come into view, so the wheel goes in steps.
    for _ in 0..8 {
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-300.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    let later = drawn(&mut vcx);
    assert!(
        later.first() > first.last() && later.len() < 40,
        "{later:?}"
    );
}

#[gpui::test]
fn a_session_whose_channels_arrive_later_opens_its_first_channel(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    cx.update(|cx| {
        let nav = models.read(cx).navigator.clone();
        nav.update(cx, |n, _| n.open_server(session()));
    });
    let m = models.clone();
    let (shell, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(Chat(Rc::default())), w, cx))
        });
    assert_eq!(vcx.read_entity(&shell, |s, _| s.open_channel()), None);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(fixtures::ready(session(), 3), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(
        vcx.read_entity(&shell, |s, _| s.open_channel()),
        Some(ch(fixtures::GENERAL))
    );
}

/// A message appended below the last row leaves no gap: the row that was
/// last keeps the height the list measured for it, and the space under the
/// newest row stays the list's bottom padding, above the typing line.
#[gpui::test]
fn an_appended_message_leaves_no_gap_above_it(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let typing = bounds(&mut vcx, "typing-line");
    let composer = bounds(&mut vcx, "composer");
    assert_eq!(typing.bottom(), composer.origin.y);
    let last = bounds(&mut vcx, "message-row-11");
    assert_eq!(last.bottom() + px(16.), typing.origin.y);

    let rows = fixtures::messages(fixtures::GENERAL, 13);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![rows[12].clone()],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let before = bounds(&mut vcx, "message-row-11");
    let newest = bounds(&mut vcx, "message-row-12");
    assert_eq!(before.bottom(), newest.origin.y, "no gap between the rows");
    assert_eq!(before.size.height, last.size.height);
    assert_eq!(newest.bottom() + px(16.), typing.origin.y);
}

/// A reply shows the quote of its original above its head, and a click on
/// a reaction chip adds the viewer's reaction (UI-26, UI-27).
#[gpui::test]
fn a_reply_quotes_its_original_and_a_chip_reacts(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, Reaction, ReactionAction, ReplyRef, ReplySnippet, Rev,
    };

    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("reply-line").is_none());
    let rows = fixtures::messages(fixtures::GENERAL, 13);
    let parent = rows[11].server_id().unwrap();
    let mut reply = (*rows[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: parent,
        snippet: Some(ReplySnippet::Live {
            author: None,
            author_name: Arc::from("CI"),
            byline: owncord_client::types::Byline::Webhook { avatar_id: None },
            text: Arc::clone(&rows[11].content),
            has_attachments: false,
        }),
    }));
    reply.reactions = Arc::new([Reaction {
        emoji: Arc::from("\u{1F44D}"),
        count: 2,
        me: false,
    }]);
    let message = reply.server_id().unwrap();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::new(reply)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let (line, tag) = (
        bounds(&mut vcx, "reply-line"),
        bounds(&mut vcx, "author-tag"),
    );
    assert!(line.contains(&tag.center()), "BOT beside the quoted name");
    click(&mut vcx, "reply-line");
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), parent)]);
    click(&mut vcx, "reaction-chip-0");
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            message,
            MessageAction::React {
                emoji: "\u{1F44D}".into(),
                action: ReactionAction::Add,
            },
        )]
    );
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

/// The hover bar's quick reaction reacts; Reply on someone else's message
/// opens the reply bar, and Enter sends the reply with its target and
/// closes the bar (UI-25, UI-26).
#[gpui::test]
fn the_hover_bar_reacts_and_replies(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-quick-0-9");
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(9),
            MessageAction::React {
                emoji: "\u{1F44D}".into(),
                action: owncord_client::types::ReactionAction::Add,
            },
        )]
    );
    assert!(vcx.debug_bounds("reply-bar").is_none());
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    assert!(vcx.debug_bounds("reply-bar").is_some());
    // The ping toggle turns the mention off.
    click(&mut vcx, "reply-ping");
    vcx.simulate_input("sure");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        *sent.9.borrow(),
        [(
            ch(fixtures::GENERAL),
            "sure".to_owned(),
            ReplyTo {
                id: row_id(9),
                ping: false,
            },
        )]
    );
    assert!(sent.0.borrow().is_empty(), "sent as a reply only");
    assert!(vcx.debug_bounds("reply-bar").is_none());
}

/// Only the row under the pointer has a bar (a bar per row made every frame
/// of a scroll slower), and its More menu stays open and works when the
/// pointer leaves the row.
#[gpui::test]
fn only_the_hovered_row_builds_a_bar_and_its_menu_keeps_it(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let drawn = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).is_some();
    hover(&mut vcx, "composer");
    assert!(!drawn(&mut vcx, "hover-bar"), "no row under the pointer");

    hover(&mut vcx, "message-row-9");
    assert!(drawn(&mut vcx, "hover-reply-9"));
    assert!(!drawn(&mut vcx, "hover-reply-7"));
    hover(&mut vcx, "message-row-7");
    assert!(drawn(&mut vcx, "hover-reply-7"));
    assert!(!drawn(&mut vcx, "hover-reply-9"), "the bar moved along");

    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-more");
    hover(&mut vcx, "composer");
    // The pointer is off the row, and the menu still works: its second
    // entry is Reply.
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    let replying = vcx.read_entity(&shell, |s, cx| s.replying(cx).map(|r| r.message));
    assert_eq!(replying, Some(row_id(9)));
    assert!(!drawn(&mut vcx, "hover-bar"), "the menu closed");
}

/// The message list is drawn again only when it is told, so the pointer
/// alone must do that on rows that start a group too (fixture rows come in
/// turns of two: the even ones start one).
#[gpui::test]
fn the_bar_follows_the_pointer_over_rows_that_start_a_group(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let drawn = |vcx: &mut VisualTestContext, name| vcx.debug_bounds(name).is_some();
    hover(&mut vcx, "composer");
    hover(&mut vcx, "message-row-8");
    assert!(drawn(&mut vcx, "hover-reply-8"));
    hover(&mut vcx, "message-row-6");
    assert!(drawn(&mut vcx, "hover-reply-6"));
    assert!(!drawn(&mut vcx, "hover-reply-8"), "the bar moved along");
    hover(&mut vcx, "composer");
    assert!(
        !drawn(&mut vcx, "hover-bar"),
        "the bar left with the pointer"
    );
}

fn react(emoji: &str, action: owncord_client::types::ReactionAction) -> MessageAction {
    MessageAction::React {
        emoji: emoji.into(),
        action,
    }
}

/// React opens the picker (every category, no Recent yet); a search finds
/// the emoji by name, a click reacts and closes the picker, and the pick
/// then leads the Recent row and the quick reactions (UI-27).
#[gpui::test]
fn the_picker_reacts_and_remembers_the_pick(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.message()),
        Some(row_id(9))
    );
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings()),
        [
            "smileys",
            "people",
            "nature",
            "food",
            "travel",
            "activities",
            "objects",
            "symbols",
            "flags"
        ]
    );
    assert!(vcx.debug_bounds("emoji-0").is_some());

    vcx.simulate_input("eyes");
    vcx.run_until_parked();
    let shown = vcx.read_entity(&picker, |p, _| p.shown());
    assert_eq!(&*shown[0], "\u{1F440}");
    assert!(
        vcx.read_entity(&picker, |p, _| p.headings()).is_empty(),
        "hits only"
    );
    click(&mut vcx, "emoji-0");
    assert_eq!(
        *sent.7.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react("\u{1F440}", Add))]
    );
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    assert!(vcx.debug_bounds("emoji-picker").is_none());

    // The pick is first in Recent and among the quick reactions.
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(
        sent.7.borrow()[1],
        (ch(fixtures::GENERAL), row_id(7), react("\u{1F440}", Add))
    );
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-react-7");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(vcx.read_entity(&picker, |p, _| p.headings())[0], "recent");
    assert_eq!(&*vcx.read_entity(&picker, |p, _| p.shown())[0], "\u{1F440}");
}

/// Escape closes the picker before anything else; Shift keeps it open for
/// several picks, and Enter picks the first emoji shown.
#[gpui::test]
fn the_picker_closes_on_escape_and_shift_keeps_it_open(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    assert!(
        vcx.debug_bounds("reply-bar").is_some(),
        "only the picker closed"
    );
    // The composer has the keys again: typing lands there, and a second
    // Escape drops the reply.
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "x");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());

    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let b = bounds(&mut vcx, "emoji-1");
    vcx.simulate_click(b.center(), gpui::Modifiers::shift());
    vcx.run_until_parked();
    assert!(
        vcx.read_entity(&shell, |s, _| s.reaction_picker().is_some()),
        "kept open"
    );
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings())[0],
        "recent",
        "the pick joins Recent at once"
    );
    vcx.simulate_input("thumbsup");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.read_entity(&shell, |s, _| s.reaction_picker().is_none()));
    let got: Vec<_> = sent.7.borrow().iter().map(|a| a.2.clone()).collect();
    assert_eq!(got, [react("\u{1F603}", Add), react("\u{1F44D}", Add)]);
}

/// The + chip after a message's reactions opens the picker; on a message
/// at the server's 20-emoji cap a new emoji sends nothing, while one it
/// already has still toggles.
/// Hovering a chip names who reacted, the viewer first; the names are read
/// once per count, and again when the count changes (UI-27).
#[gpui::test]
fn a_chip_tooltip_names_who_reacted(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, ReactionUser, Rev, UserId};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let who = |id: i64, name: &str| ReactionUser {
        id: UserId::new(id).unwrap(),
        username: name.to_owned(),
    };
    *sent.12.borrow_mut() = vec![who(2, "fox-handle"), who(1, "owl-handle"), who(99, "gone")];
    let set_count = |vcx: &mut VisualTestContext, count: u32, rev: u64| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
        row.reactions = Arc::from(vec![Reaction {
            emoji: Arc::from("👍"),
            count,
            me: true,
        }]);
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::MessageReplaced {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            row: Arc::new(row),
                        }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    let show_tip = |vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_move(gpui::point(px(5.), px(5.)), None, gpui::Modifiers::none());
        vcx.run_until_parked();
        hover(vcx, "reaction-chip-0");
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        vcx.run_until_parked();
    };
    set_count(&mut vcx, 3, 2);
    show_tip(&mut vcx);
    assert!(vcx.debug_bounds("reaction-tooltip").is_some());
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.reaction_tooltip(cx))
            .as_deref(),
        Some("owl (you), fox and gone reacted with :+1:")
    );
    assert_eq!(*sent.13.borrow(), [(row_id(9), "👍".to_owned())]);

    // The same count is not read again; a new one is.
    show_tip(&mut vcx);
    assert_eq!(sent.13.borrow().len(), 1);
    set_count(&mut vcx, 4, 3);
    show_tip(&mut vcx);
    assert_eq!(sent.13.borrow().len(), 2);
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.reaction_tooltip(cx))
            .as_deref(),
        Some("owl (you), fox, gone and 1 other reacted with :+1:")
    );
}

#[gpui::test]
fn the_plus_chip_opens_the_picker_and_the_cap_holds(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Remove;
    use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, Rev, WindowKey};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let face = |n: u32| char::from_u32(0x1F600 + n).unwrap().to_string();
    let mut rev = 1;
    let mut with = |vcx: &mut VisualTestContext, reactions: u32| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
        row.reactions = (0..reactions)
            .map(|n| Reaction {
                emoji: Arc::from(face(n)),
                count: 1,
                me: n == 0,
            })
            .collect();
        rev += 1;
        let replaced = DeltaKind::MessageReplaced {
            window: WindowKey(ch(fixtures::GENERAL)),
            row: Arc::new(row),
        };
        let group = DeltaGroup::new(session(), Rev(rev), vec![replaced]);
        vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        vcx.run_until_parked();
    };
    let picking =
        |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.reaction_picker().is_some());
    with(&mut vcx, 20);
    click(&mut vcx, "reaction-add");
    assert!(!picking(&mut vcx), "greyed out at the cap");

    // The 20th arrives while the picker is open: a new emoji is not sent.
    with(&mut vcx, 19);
    click(&mut vcx, "reaction-add");
    assert!(picking(&mut vcx));
    with(&mut vcx, 20);
    vcx.simulate_input("eyes");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(sent.7.borrow().is_empty(), "a 21st emoji is not sent");
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(
        said[0].message,
        "This message has reached the reaction limit (20)"
    );

    with(&mut vcx, 19);
    click(&mut vcx, "reaction-add");
    with(&mut vcx, 20);
    vcx.simulate_input(&face(0));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        *sent.7.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react(&face(0), Remove))]
    );
}

/// Escape drops the reply; the viewer's own message offers no Reply in
/// the bar, and its Delete asks first, then deletes (UI-28).
#[gpui::test]
fn escape_drops_a_reply_and_delete_asks_first(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());

    hover(&mut vcx, "message-row-11");
    assert!(vcx.debug_bounds("hover-reply-11").is_none(), "own message");
    click(&mut vcx, "hover-delete-11");
    assert!(sent.7.borrow().is_empty(), "nothing before the confirm");
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.7.borrow(),
        [(ch(fixtures::GENERAL), row_id(11), MessageAction::Delete)]
    );
}

/// Up in the empty composer edits the viewer's last message in place;
/// Enter saves the trimmed text, and unchanged text sends nothing. Up in a
/// composer with text is the caret's (UI-28).
#[gpui::test]
fn up_in_the_empty_composer_edits_the_last_own_message(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let editing = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.editing());
    let original = fixtures::messages(fixtures::GENERAL, 12)[11]
        .content
        .to_string();

    vcx.simulate_keystrokes("up");
    assert_eq!(editing(&mut vcx), Some(row_id(11)));
    assert!(vcx.debug_bounds("edit-field").is_some());
    vcx.simulate_keystrokes("enter");
    assert_eq!(editing(&mut vcx), None, "Enter closes the field");
    assert!(sent.7.borrow().is_empty(), "unchanged text sends nothing");

    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again  ");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(11),
            MessageAction::Edit {
                content: format!("{original} again"),
            },
        )]
    );
    assert!(vcx.debug_bounds("edit-field").is_none());
    assert_eq!(
        composer_text(&shell, &mut vcx),
        "",
        "the composer kept nothing"
    );

    vcx.simulate_input("x");
    vcx.simulate_keystrokes("up");
    assert_eq!(editing(&mut vcx), None, "Up with text moves the caret");
}

/// An edit the server refuses opens again with the text and says so; when
/// the channel was left meanwhile nothing opens there.
#[gpui::test]
fn a_refused_edit_opens_again_with_its_text(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.15.set(Some(ActionOutcome::Refused(None)));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let text = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            s.edit_field().map(|f| f.value(cx).to_string())
        })
    };
    assert!(text(&mut vcx).unwrap().ends_with(" again"));
    assert!(vcx.debug_bounds("edit-error").is_some());
    vcx.simulate_input("!");
    vcx.run_until_parked();
    assert!(text(&mut vcx).unwrap().ends_with(" again!"));
    assert!(vcx.debug_bounds("edit-error").is_none(), "typing clears it");

    // Saved and left before the answer is read.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.save_edit(window, cx);
            s.select_channel(ch(2), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(text(&mut vcx), None);

    // Saved, then another edit begun and closed before the answer is read.
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| s.select_channel(ch(fixtures::GENERAL), cx));
        window.refresh();
    });
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" once more");
    let row = fixtures::messages(fixtures::GENERAL, 12)[11].clone();
    let sends = sent.7.borrow().len();
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.save_edit(window, cx);
            s.start_edit(&row, window, cx);
            s.cancel_edit(window, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(sent.7.borrow().len(), sends + 1);
    assert_eq!(text(&mut vcx), None, "the newer edit ends the older one");
}

/// The edit field shows a mention by its name, and saving stores the id
/// again; saving it untouched sends nothing.
#[gpui::test]
fn the_edit_field_shows_names_and_saves_ids(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (id, name) = vcx.read_entity(&models, |m, cx| {
        let member = &m.members.read(cx).members()[1];
        (member.user, member.name.to_string())
    });
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.content = Arc::from(format!("hi <@{id}>"));
    let row = Arc::new(row);
    let edit = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
        vcx.run_until_parked();
    };
    edit(&mut vcx);
    let shown = vcx.read_entity(&shell, |s, cx| {
        s.edit_field().unwrap().value(cx).to_string()
    });
    assert_eq!(shown, format!("hi @{name}"));
    vcx.simulate_keystrokes("enter");
    assert!(sent.7.borrow().is_empty());
    edit(&mut vcx);
    vcx.simulate_input(" yo");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.7.borrow().last().unwrap().2,
        MessageAction::Edit {
            content: format!("hi <@{id}> yo")
        }
    );
}

/// Up edits the last own message even when newer messages from others
/// pushed it above the fold: the list scrolls the field into view.
#[gpui::test]
fn up_reveals_a_last_own_message_above_the_fold(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let texts: Vec<String> = (0..52).map(|n| format!("line {n}")).collect();
    let others: Vec<_> = fixtures::messages_with(fixtures::GENERAL, &texts)[12..]
        .iter()
        .map(|r| {
            let mut r = (**r).clone();
            r.author = fixtures::messages(fixtures::GENERAL, 12)[9].author;
            Arc::new(r)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: others,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("message-row-11").is_none(),
        "the own message is above the fold"
    );
    vcx.simulate_keystrokes("up");
    assert_eq!(
        vcx.read_entity(&shell, |s, _| s.editing()),
        Some(row_id(11))
    );
    assert!(
        vcx.debug_bounds("edit-field").is_some(),
        "scrolled into view"
    );
}

/// Escape and the cancel link close the edit without saving and give the
/// composer the focus back; saving blank text asks to delete instead.
#[gpui::test]
fn escape_cancels_an_edit_and_blank_text_asks_to_delete(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let editing = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, _| s.editing());
    hover(&mut vcx, "message-row-9");
    assert!(
        vcx.debug_bounds("hover-edit-9").is_none(),
        "not the viewer's"
    );
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    assert_eq!(editing(&mut vcx), Some(row_id(11)));
    vcx.simulate_keystrokes("escape");
    assert_eq!(editing(&mut vcx), None);
    let focused = vcx.update(|window, cx| shell.read(cx).composer().is_focused(window, cx));
    assert!(focused, "the composer has the focus back");

    // An Escape that ends an input method's composition keeps the edit,
    // and in the composer it keeps a reply.
    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    let field = vcx.read_entity(&shell, |s, _| s.edit_field().cloned().unwrap());
    vcx.update(|window, cx| field.simulate_preedit("ka", 2, window, cx));
    vcx.simulate_keystrokes("escape");
    assert_eq!(editing(&mut vcx), Some(row_id(11)), "the composition only");
    click(&mut vcx, "edit-cancel");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    preedit(&shell, &mut vcx, "ka", 2);
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_some(), "the reply stays");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("reply-bar").is_none());
    vcx.update(|window, cx| {
        let composer = shell.read(cx).composer().clone();
        composer.set_value("", window, cx);
    });

    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    click(&mut vcx, "edit-cancel");
    assert_eq!(editing(&mut vcx), None, "the cancel link");

    hover(&mut vcx, "message-row-11");
    click(&mut vcx, "hover-edit-11");
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.simulate_keystrokes("enter");
    assert_eq!(editing(&mut vcx), None);
    assert!(sent.7.borrow().is_empty(), "nothing before the confirm");
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.7.borrow(),
        [(ch(fixtures::GENERAL), row_id(11), MessageAction::Delete)]
    );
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

/// The pin button opens the channel's pins in place of the member list;
/// Unpin sends the unpin and the card stays until the server's pin change
/// arrives (a refused unpin leaves it); Escape closes the panel and the
/// members come back (UI-29).
#[gpui::test]
fn the_pin_button_opens_the_pins_in_place_of_the_members(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.10.borrow_mut() = vec![pinned(3)];
    assert!(vcx.debug_bounds("member-list").is_some());
    click(&mut vcx, "toggle-pins");
    assert!(vcx.debug_bounds("pins-panel").is_some());
    assert!(vcx.debug_bounds("member-list").is_none(), "in its place");
    assert!(vcx.debug_bounds("pin-card-0").is_some());
    assert_eq!(sent.11.get(), 1, "read once");

    let (panel, unpin) = (
        bounds(&mut vcx, "pins-panel"),
        bounds(&mut vcx, "pin-unpin-0"),
    );
    assert!(
        unpin.right() <= panel.right(),
        "the card fits the panel: {unpin:?} {panel:?}"
    );
    click(&mut vcx, "pin-unpin-0");
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(3),
            MessageAction::Pin { pinned: false },
        )]
    );
    assert!(
        vcx.debug_bounds("pin-card-0").is_some(),
        "kept until the server says"
    );
    sent.10.borrow_mut().clear();
    pins_changed(&models, &mut vcx, fixtures::GENERAL, 2);
    assert!(vcx.debug_bounds("pin-card-0").is_none());
    assert!(vcx.debug_bounds("pins-empty").is_some());

    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    assert!(
        vcx.debug_bounds("member-list").is_some(),
        "the members are back"
    );
    assert_eq!(vcx.read_entity(&shell, |s, _| s.pins()), None);
}

/// A "pinned a message" row is one line with the pin icon, never the
/// server's fallback text; its "pinned messages" opens the pins panel.
#[gpui::test]
fn a_pin_row_says_who_pinned_and_opens_the_pins(cx: &mut TestAppContext) {
    use owncord_client::types::{
        ChatMessageKind, DeltaGroup, DeltaKind, GroupEvent, Rev, WindowKey,
    };
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.10.borrow_mut() = vec![pinned(3)];
    let mut row = (*fixtures::group_row(
        fixtures::GENERAL,
        500,
        2,
        ChatMessageKind::PinAdd,
        GroupEvent::default(),
    ))
    .clone();
    row.reply = Some(Arc::new(owncord_client::types::ReplyRef {
        id: row_id(3),
        snippet: None,
    }));
    let row = Arc::new(row);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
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
    let link = bounds(&mut vcx, "kind-row-pins-12");
    // "Name pinned a message to": the first link shows that message.
    vcx.simulate_click(
        gpui::point(link.left() + link.size.width * 0.27, link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert_eq!(jumps(&sent), [(ch(fixtures::GENERAL), row_id(3))]);
    assert!(vcx.debug_bounds("pins-panel").is_none());
    vcx.simulate_click(
        gpui::point(link.right() - px(20.), link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-panel").is_some());
    assert_eq!(sent.11.get(), 1, "read once");
    // A second click leaves it open.
    vcx.simulate_click(
        gpui::point(link.right() - px(20.), link.center().y),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-panel").is_some());
}

/// The quote of a deleted original is not a link: there is nothing to show.
#[gpui::test]
fn a_deleted_originals_quote_does_not_jump(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{ReplyRef, ReplySnippet};

    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut reply = (*fixtures::messages(fixtures::GENERAL, 13)[12]).clone();
    reply.reply = Some(Arc::new(ReplyRef {
        id: row_id(11),
        snippet: Some(ReplySnippet::Deleted),
    }));
    append(&models, &mut vcx, 2, Arc::new(reply));
    click(&mut vcx, "reply-line");
    assert!(jumps(&sent).is_empty());
}

/// Jump on a pin card shows the message; the panel stays beside the chat,
/// and closes when it covers the chat (a folded window).
#[gpui::test]
fn a_pin_card_jumps_to_its_message(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    *sent.10.borrow_mut() = vec![pinned(3)];
    click(&mut vcx, "toggle-pins");
    click(&mut vcx, "pin-jump-0");
    let asked = (ch(fixtures::GENERAL), row_id(3));
    assert_eq!(jumps(&sent), [asked]);
    assert!(vcx.debug_bounds("pins-panel").is_some());

    vcx.simulate_resize(size(px(640.), px(480.)));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("pins-overlay").is_some());
    click(&mut vcx, "pin-jump-0");
    assert_eq!(jumps(&sent), [asked, asked]);
    assert!(vcx.debug_bounds("pins-overlay").is_none());
}

/// A message link opens its channel and jumps; one to a channel the viewer
/// does not see changes nothing; one into a thread opens the thread beside
/// its parent channel.
#[gpui::test]
fn a_message_link_opens_the_conversation_it_names(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let place = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let n = models.read(cx).navigator.read(cx);
            (n.main_channel(), n.thread_panel())
        })
    };
    let jump = |vcx: &mut VisualTestContext, channel: i64| {
        shell.update(vcx, |s, cx| s.jump_to(ch(channel), row_id(3), cx));
        vcx.run_until_parked();
    };
    jump(&mut vcx, 9_999);
    assert_eq!(place(&mut vcx), (Some(ch(fixtures::GENERAL)), None));
    assert!(jumps(&sent).is_empty(), "nothing to show");

    jump(&mut vcx, 2);
    assert_eq!(place(&mut vcx), (Some(ch(2)), None));
    assert_eq!(jumps(&sent), [(ch(2), row_id(3))]);

    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    jump(&mut vcx, 50);
    assert_eq!(
        place(&mut vcx),
        (Some(ch(fixtures::GENERAL)), Some(ch(50))),
        "beside its parent channel"
    );
    assert_eq!(jumps(&sent).last(), Some(&(ch(50), row_id(3))));

    // A jump inside the shown thread leaves the main pane alone, and its
    // flash ends like the main pane's.
    let target = row_id(3);
    let w = WindowKey(ch(50));
    let mark = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            models
                .read(cx)
                .open_window(w)
                .and_then(|win| win.read(cx).highlight())
        })
    };
    vcx.update(|_, cx| {
        use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
        models.update(cx, |m, cx| {
            let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
            row.channel = ch(50);
            let kinds = vec![
                DeltaKind::MessagesAppended {
                    window: w,
                    rows: vec![Arc::new(row)],
                },
                DeltaKind::JumpTarget {
                    window: w,
                    message: target,
                    landing: owncord_client::types::JumpLanding::Found,
                },
            ];
            m.apply_group(DeltaGroup::new(session(), Rev(3), kinds), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(mark(&mut vcx), Some(target));
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(1500));
    vcx.run_until_parked();
    assert_eq!(mark(&mut vcx), None, "the flash ends in the thread too");
}

/// In a folded window the pins and the member overlay take turns: opening
/// one closes the other.
#[gpui::test]
fn folded_pins_and_members_take_turns(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(640.), px(480.)));
    *sent.10.borrow_mut() = vec![pinned(3)];
    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_some());

    for n in [
        "toggle-pins",
        "server-tabs",
        "server-add",
        "server-tab-0",
        "toggle-members",
    ] {
        eprintln!("{n} {:?}", vcx.debug_bounds(n));
    }
    let last = bounds(&mut vcx, "toggle-members").right();
    assert!(last <= px(640.), "the bar fits the window");
    click(&mut vcx, "toggle-pins");
    assert!(vcx.debug_bounds("pins-overlay").is_some());
    assert!(
        vcx.debug_bounds("member-overlay").is_none(),
        "the members do not cover the pins"
    );

    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("member-overlay").is_some());
    assert!(vcx.debug_bounds("pins-overlay").is_none());
}

/// A pin change in the panel's channel reads the pins again (one in
/// another channel does not); leaving the channel closes the panel.
#[gpui::test]
fn a_pin_change_reads_the_pins_again_and_leaving_closes_them(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.10.borrow_mut() = vec![pinned(3)];
    click(&mut vcx, "toggle-pins");
    assert_eq!(sent.11.get(), 1);

    *sent.10.borrow_mut() = vec![pinned(5), pinned(3)];
    pins_changed(&models, &mut vcx, fixtures::GENERAL, 2);
    assert_eq!(sent.11.get(), 2, "read again");
    let shown = vcx.read_entity(&shell, |s, _| s.pins()).unwrap();
    assert_eq!(shown.len(), 2);
    assert!(vcx.debug_bounds("pin-card-1").is_some());

    pins_changed(&models, &mut vcx, 2, 3);
    assert_eq!(sent.11.get(), 2, "another channel's pins");

    vcx.simulate_keystrokes("alt-down");
    assert!(
        vcx.debug_bounds("pins-panel").is_none(),
        "its channel was left"
    );
    assert!(vcx.debug_bounds("member-list").is_some());
}

/// The open channel is removed: the shell opens the first text channel.
#[gpui::test]
fn a_removed_open_channel_opens_the_first_one(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::ChannelRemoved { channel: ch(2) }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(
        said[0].message,
        "You no longer have access to this channel, or it was deleted"
    );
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

/// Unsent text stays with its conversation: leaving parks it, coming back
/// brings it back, and other conversations start empty.
#[gpui::test]
fn a_draft_stays_with_its_channel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("half a thought");
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "half a thought");
    assert!(sent.0.borrow().is_empty());
}

/// A draft keeps its picked mention and its reply through a channel switch,
/// each change is handed over to be kept, and the send hands over nothing.
#[gpui::test]
fn a_draft_keeps_its_mention_and_reply_until_it_is_sent(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let reply = ReplyTo {
        id: row_id(9),
        ping: true,
    };
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-reply-9");
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    {
        let kept = sent.21.borrow();
        let (channel, draft) = kept.last().expect("handed over");
        assert_eq!((*channel, draft.text.as_str()), (ch(1), "hey @fox "));
        assert_eq!(draft.mentions, [("@fox".to_owned(), "<@2>".to_owned())]);
        assert_eq!(draft.reply.as_ref().map(|r| r.0), Some(reply));
    }
    let handed = sent.21.borrow().len();
    vcx.simulate_keystrokes("alt-down");
    assert!(
        vcx.debug_bounds("reply-bar").is_none(),
        "not in this channel"
    );
    vcx.simulate_keystrokes("alt-up");
    assert!(vcx.debug_bounds("reply-bar").is_some());
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(sent.21.borrow().len(), handed, "a switch changes nothing");

    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.9.borrow().as_slice(),
        [(ch(1), "hey <@2> ".to_owned(), reply)]
    );
    let last = sent.21.borrow().last().cloned();
    assert_eq!(last, Some((ch(1), Default::default())), "nothing left");
}

/// An input method composes, then commits; the composed text is sent with
/// the next Enter, never the marked text on its own.
#[gpui::test]
fn a_composition_commits_then_sends(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "ni'hao", 6);
    let composing = vcx.update(|_, cx| shell.read(cx).composer().is_composing(cx));
    assert!(composing);
    preedit(&shell, &mut vcx, "你好", 2);
    commit(&shell, &mut vcx, "你好");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "你好".to_owned())]
    );
}

/// Edge case: the channel changes while an input method is composing. The
/// shown composition is kept as typed text in the old channel's draft (as
/// the platforms do when a field loses focus) and the new channel starts
/// empty and not composing.
#[gpui::test]
fn switching_channels_mid_composition_parks_the_shown_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("x ");
    preedit(&shell, &mut vcx, "日本語", 3);
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(composer_text(&shell, &mut vcx), "");
    let composing = vcx.update(|_, cx| shell.read(cx).composer().is_composing(cx));
    assert!(!composing);
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "x 日本語");
    assert!(sent.0.borrow().is_empty());
}

/// Edge case: an Enter reaches the composer while it still holds marked
/// text (the input method dropped its composition without saying so). That
/// Enter ends the composition and keeps the text; the next one sends it.
#[gpui::test]
fn an_enter_during_a_stale_composition_does_not_send(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "にほん", 3);
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "にほん");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "にほん".to_owned())]
    );
}

/// A message over the server's length limit stays in the composer.
#[gpui::test]
fn a_too_long_message_is_not_sent(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let long = "字".repeat(owncord_client::types::MAX_MESSAGE_CHARS + 1);
    commit(&shell, &mut vcx, &long);
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    assert_eq!(
        composer_text(&shell, &mut vcx).chars().count(),
        long.chars().count()
    );
}

/// Shift+Enter starts a new line; Enter sends both lines.
#[gpui::test]
fn shift_enter_is_a_newline(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("one");
    vcx.simulate_keystrokes("shift-enter");
    vcx.simulate_input("two");
    assert!(sent.0.borrow().is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "one\ntwo");
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().as_slice(),
        [(session(), ch(1), "one\ntwo".to_owned())]
    );
    assert_eq!(composer_text(&shell, &mut vcx), "");
}

/// Edge case: the input method's caret sat inside the composition when an
/// Enter ended it; typing goes on after the kept text, not inside it.
#[gpui::test]
fn typing_after_an_ended_composition_goes_to_the_end(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    preedit(&shell, &mut vcx, "にほん", 1);
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "にほんx");
}
/// UI-08: tabs that do not fit shrink to icons, then the rest go behind
/// `+N`; the active tab stays whole, and a click opens a server.
#[gpui::test]
fn server_tabs_fold_into_icons_and_a_more_menu(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let servers = vcx.read_entity(&models, |m, _| m.servers.clone());
    vcx.update(|_, cx| {
        servers.update(cx, |s, _| {
            for i in 0..12 {
                let session = SessionId::new(100 + i).unwrap();
                s.signed_in(
                    &format!("s{i}"),
                    &format!("A rather long server name {i}"),
                    session,
                );
            }
            s.activate(session());
        });
    });
    // The first frame measures the tab area, the second fits it.
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    let area = bounds(&mut vcx, "server-tabs");
    let more = bounds(&mut vcx, "server-tabs-more");
    assert!(
        more.right() <= area.right() + px(0.5),
        "{more:?} in {area:?}"
    );
    let active = bounds(&mut vcx, "server-tab-0");
    let icon = bounds(&mut vcx, "server-tab-1");
    assert!(icon.size.width < active.size.width, "the others are icons");

    vcx.simulate_click(icon.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let active = vcx.read_entity(&servers, |s, _| s.active().and_then(|e| e.session));
    assert_eq!(active, SessionId::new(100));
    let _ = shell;
}

/// UI-09: Ctrl+K focuses the search field; typing lists channels before
/// servers, Down picks the next, Enter opens it and the composer gets the
/// focus back.
#[gpui::test]
fn ctrl_k_jumps_to_a_channel(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    let labels: Vec<String> = vcx.read_entity(&shell, |s, cx| {
        s.jump_results(cx)
            .iter()
            .map(|r| r.label.to_string())
            .collect()
    });
    assert_eq!(labels, ["music", "games", "Game room", "chat.example:8443"]);
    bounds(&mut vcx, "jump-results");

    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    vcx.simulate_input("hi");
    let typed = vcx.read_entity(&shell, |s, cx| s.composer().value(cx));
    assert_eq!(typed.as_ref(), "hi");

    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zzz");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-results").is_none(),
        "Escape closes it"
    );
}

/// Ctrl+K lists everything before the user types: what is unread first, then
/// channels by the sidebar's order with their category and the DMs, then the
/// other servers, each with its unread mark. A muted channel is marked for a mention only.
#[gpui::test]
fn ctrl_k_lists_every_place_with_its_marks(cx: &mut TestAppContext) {
    use feat_chat::views::search::{JumpItem, JumpTarget};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let other = SessionId::new(77).unwrap();
    vcx.update(|_, cx| {
        let dms = vec![fixtures::dm(100, "ann", 2, "hello")];
        fixtures::set_dms(&models, session(), dms, cx);
        for (channel, unread, mentions) in [(2, 4, 0), (3, 4, 0), (4, 4, 2), (100, 1, 0)] {
            fixtures::set_unread(&models, session(), channel, unread, mentions, cx);
        }
        let m = models.read(cx);
        let (levels, servers) = (m.notify_levels.clone(), m.servers.clone());
        levels.update(cx, |l, cx| {
            l.mute("chat.example:8443", ch(3), None, cx);
            l.mute("chat.example:8443", ch(4), None, cx);
        });
        servers.update(cx, |s, _| s.signed_in("other.example", "Other", other));
    });
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    let list = |vcx: &mut VisualTestContext| -> Vec<_> {
        vcx.read_entity(&shell, |s, cx| s.jump_results(cx).to_vec())
    };
    let all = list(&mut vcx);
    let seen: Vec<_> = all
        .iter()
        .map(|i| {
            let detail = i.detail.as_ref().map_or("", |d| d.as_ref());
            (i.label.as_ref(), detail, i.unread, i.mentions)
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("games", "Text Channels", true, 0),
            ("photos", "Text Channels", false, 2),
            ("ann", "", true, 0),
            ("general", "Text Channels", false, 0),
            ("music", "Text Channels", false, 0),
            ("Lounge", "Voice Channels", false, 0),
            ("Game room", "Voice Channels", false, 0),
            ("Other", "", false, 0),
        ]
    );
    bounds(&mut vcx, "jump-unread-0");
    assert!(vcx.debug_bounds("jump-unread-3").is_none());

    // The DM opens in the main pane, a voice channel is joined.
    vcx.simulate_input("ANN");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(100)));
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("lou");
    assert!(matches!(
        list(&mut vcx)[..],
        [JumpItem {
            target: JumpTarget::Channel(..),
            ..
        }]
    ));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.5.borrow().last(),
        Some(&VoiceAsk::Join(session(), ch(10)))
    );
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(100)), "still there");

    // People by name, but for the one with a DM (user 2) and the user.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("o");
    let people: Vec<_> = list(&mut vcx)
        .into_iter()
        .filter_map(|i| match i.target {
            JumpTarget::Person(_, user) => Some((i.label.to_string(), user)),
            _ => None,
        })
        .collect();
    assert!(people.len() >= 2, "{people:?}");
    assert!(people.iter().all(|(_, u)| ![1, 2].contains(&u.get())));
    let (name, user) = people[0].clone();
    vcx.simulate_keystrokes("escape ctrl-k");
    vcx.simulate_input(&name);
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.8.borrow().last(), Some(&(session(), user)));
}

/// Edge case: a message moves a DM up while the list is open. The list and
/// the pick stand still, and Enter opens the DM that is picked.
#[gpui::test]
fn a_message_does_not_move_the_picked_dm(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let set = |order: [i64; 2], vcx: &mut VisualTestContext| {
        let dm = |id| match id {
            100 => fixtures::dm(100, "zed one", 2, "hello"),
            _ => fixtures::dm(101, "zed two", 3, "hi"),
        };
        vcx.update(|_, cx| fixtures::set_dms(&models, session(), order.map(dm).to_vec(), cx));
        vcx.run_until_parked();
    };
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.read_entity(&shell, |s, cx| {
            let list = s.jump_results(cx);
            list.iter().map(|i| i.label.to_string()).collect()
        })
    };
    set([100, 101], &mut vcx);
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zed");
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    let before = labels(&mut vcx);
    assert_eq!(before.len(), 2);
    let picked = if before[1] == "zed one" { 100 } else { 101 };
    for order in [[101, 100], [100, 101]] {
        set(order, &mut vcx);
        assert_eq!(labels(&mut vcx), before);
    }
    set([101, 100], &mut vcx);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(picked)));

    // A DM that is gone opens nothing: the list shows what there is.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("zed one");
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let left = vec![fixtures::dm(101, "zed two", 3, "hi")];
        fixtures::set_dms(&models, session(), left, cx);
    });
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(labels(&mut vcx).is_empty());
}

/// Edge case: more places than fit. The arrow keys scroll the picked one
/// into view, and Up from the first goes round to the last.
#[gpui::test]
fn the_jump_list_scrolls_with_the_pick(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        let dms = (0..30)
            .map(|n| fixtures::dm(100 + n, &format!("ann{n}"), 2, "hello"))
            .collect();
        fixtures::set_dms(&models, session(), dms, cx);
    });
    vcx.simulate_keystrokes("ctrl-k");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-result-0");
    assert!(vcx.debug_bounds("jump-result-35").is_none());
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let popup = bounds(&mut vcx, "jump-results");
    let last = bounds(&mut vcx, "jump-result-35");
    assert!(last.bottom() <= popup.bottom());
    let field = bounds(&mut vcx, "search");
    assert!(popup.top() >= field.bottom(), "the field stays in view");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(129)));
}

/// UI-08 and UI-13: an unread counter reaches the server tab and the typing
/// line names who types.
#[gpui::test]
fn unread_counts_reach_the_tab_and_end_with_the_channel(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UnreadRow, UserId};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = UnreadRow::default();
    row.unread = 4;
    row.mentions = 2;
    let apply = |kinds: Vec<DeltaKind>, rev: u64, vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
            });
        });
        vcx.run_until_parked();
    };
    let tab = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let m = models.read(cx);
            let e = m.servers.read(cx).active().cloned().unwrap();
            (e.unread, e.mentions)
        })
    };
    apply(
        vec![
            DeltaKind::UnreadChanged {
                channel: ch(2),
                unread: row,
            },
            DeltaKind::TypingChanged {
                channel: ch(fixtures::GENERAL),
                users: vec![UserId::new(1).unwrap(), UserId::new(99).unwrap()].into(),
            },
        ],
        2,
        &mut vcx,
    );
    assert_eq!(tab(&mut vcx), (true, 2));
    let typing = vcx.update(|_, cx| {
        let m = models.read(cx);
        m.activity
            .read(cx)
            .typing(session(), ch(fixtures::GENERAL))
            .len()
    });
    assert_eq!(typing, 2);
    let line = vcx.update(|_, cx| shell.read(cx).typing_text(cx));
    assert_eq!(line.as_deref(), Some("owl and Someone are typing..."));
    let _ = bounds(&mut vcx, "typing-line");
    let _ = bounds(&mut vcx, "member-list");
    // A channel that goes away takes its counters with it.
    apply(
        vec![DeltaKind::ChannelRemoved { channel: ch(2) }],
        3,
        &mut vcx,
    );
    assert_eq!(tab(&mut vcx), (false, 0));
}

/// UI-14: a click on the user bar's name opens the status menu; a status
/// goes out with the custom status left alone, Enter in the field sets the
/// custom status, and Escape closes the menu.
#[gpui::test]
fn the_status_menu_sets_a_status_and_a_custom_status(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UserId};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
    });
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let b = bounds(vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    click(&mut vcx, "user-identity");
    bounds(&mut vcx, "status-menu");
    click(&mut vcx, "status-dnd");
    assert!(
        vcx.debug_bounds("status-menu").is_none(),
        "closes on a pick"
    );
    assert_eq!(sent.3.borrow().as_slice(), &[(Some(UserStatus::Dnd), None)]);
    // The session puts the pick in the viewer's member row at once; the bar
    // reads it there.
    let row = owncord_client::types::PresenceRow::new(UserStatus::Dnd);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::PresenceChanged {
                        user: UserId::new(1).unwrap(),
                        presence: Arc::new(row),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| shell.read(cx).own_presence(cx).status);
    assert_eq!(shown, UserStatus::Dnd);

    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input("  heads down ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(
        sent.3.borrow().last(),
        Some(&(None, Some("heads down".to_owned()))),
        "a custom status keeps the chosen status"
    );
    assert!(vcx.debug_bounds("status-menu").is_none());

    click(&mut vcx, "user-identity");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("status-menu").is_none(),
        "Escape closes it"
    );
    assert_eq!(sent.3.borrow().len(), 2);
}

/// A lost connection shows the offline banner with Retry now; the press
/// reaches the client; the banner goes once the session is back.
#[gpui::test]
fn the_offline_banner_offers_retry_until_reconnected(cx: &mut TestAppContext) {
    use owncord_client::types::{AttemptId, ConnectionState};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let placeholder = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.composer().placeholder(cx).to_string())
    };
    let online = placeholder(&mut vcx);
    assert!(vcx.debug_bounds("offline-banner").is_none());
    let set = |vcx: &mut VisualTestContext, state: ConnectionState| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                if s.set_state(session(), &state) {
                    cx.notify();
                }
            });
        });
        vcx.run_until_parked();
    };
    set(
        &mut vcx,
        ConnectionState::Reconnecting {
            failures: 1,
            retry_at: std::time::Instant::now() + std::time::Duration::from_secs(30),
            can_retry_now: true,
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert_ne!(placeholder(&mut vcx), online);
    let retry = bounds(&mut vcx, "offline-retry-now");
    vcx.simulate_click(retry.center(), gpui::Modifiers::none());
    assert_eq!(sent.4.borrow().as_slice(), [session()]);

    set(
        &mut vcx,
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_none());

    // An announced restart is told, and everything still works.
    let at = std::time::Instant::now() + std::time::Duration::from_secs(5);
    set(
        &mut vcx,
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: Some(at),
        },
    );
    assert!(vcx.debug_bounds("offline-banner").is_some());
    assert!(vcx.debug_bounds("offline-retry-now").is_none());
    assert_eq!(placeholder(&mut vcx), online);
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let b = bounds(vcx, name);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// A voice channel's row asks to join it once; a click on the channel the
/// call is already in (or joining) asks nothing.
#[gpui::test]
fn a_voice_channel_click_joins_it_once(cx: &mut TestAppContext) {
    use owncord_client::types::CallStatus;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let lounge = ch(fixtures::LOUNGE);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.click_voice_channel(lounge, cx)));
    assert_eq!(
        sent.5.borrow().as_slice(),
        [VoiceAsk::Join(session(), lounge)]
    );
    // The client reports the join under way: a second click is a no-op.
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(
                CallStatus::Joining {
                    session: session(),
                    channel: lounge,
                    moved: false,
                },
                std::time::Instant::now(),
                cx,
            );
        });
        shell.update(cx, |s, cx| s.click_voice_channel(lounge, cx));
    });
    assert_eq!(sent.5.borrow().len(), 1, "{:?}", sent.5.borrow());
    // Another voice channel moves the call.
    let game = ch(11);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.click_voice_channel(game, cx)));
    assert_eq!(
        sent.5.borrow().last(),
        Some(&VoiceAsk::Join(session(), game))
    );
}

/// UI-74: a camera icon on a person whose camera is on, and a red LIVE on
/// one who shares their screen; both go when they stop.
#[gpui::test]
fn people_in_voice_show_their_camera_and_live(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, VoiceStateRow};
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let roster = |vcx: &mut VisualTestContext, rev, camera, screenshare| {
        let row = VoiceStateRow {
            channel_id: ch(fixtures::LOUNGE),
            user_id: owncord_client::types::UserId::new(2).unwrap(),
            muted: false,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera,
            screenshare,
        };
        let kinds = vec![DeltaKind::VoiceRosterChanged {
            roster: vec![row].into(),
            resyncs: 0,
        }];
        let group = DeltaGroup::new(session(), Rev(rev), kinds);
        vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        vcx.run_until_parked();
    };
    assert!(vcx.debug_bounds("participant-camera").is_none());
    assert!(vcx.debug_bounds("live-badge").is_none());
    roster(&mut vcx, 50, true, true);
    let camera = bounds(&mut vcx, "participant-camera");
    assert!(camera.right() <= bounds(&mut vcx, "live-badge").left());
    roster(&mut vcx, 51, false, false);
    assert!(vcx.debug_bounds("participant-camera").is_none());
    assert!(vcx.debug_bounds("live-badge").is_none());
}

/// UI-11: the panel shows only in a call, with the secured chip and the
/// timer; the red button leaves. The unbuilt buttons ask nothing.
#[gpui::test]
fn the_voice_panel_shows_the_call_and_leaves_it(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(
        vcx.debug_bounds("voice-panel").is_none(),
        "no call, no panel"
    );
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(761), cx);
    });
    vcx.run_until_parked();
    let panel = bounds(&mut vcx, "voice-panel");
    let bar = bounds(&mut vcx, "user-bar");
    assert!(
        panel.bottom() <= bar.top() + px(1.),
        "{panel:?} above {bar:?}"
    );
    bounds(&mut vcx, "voice-secured");
    bounds(&mut vcx, "voice-timer");
    assert!(
        vcx.debug_bounds("voice-ping").is_none(),
        "no stats, no ping"
    );
    assert!(
        vcx.debug_bounds("voice-camera").is_none(),
        "no camera button without calls with video"
    );
    click(&mut vcx, "voice-screen");
    click(&mut vcx, "voice-music");
    assert!(sent.5.borrow().is_empty(), "{:?}", sent.5.borrow());
    click(&mut vcx, "voice-leave");
    assert_eq!(sent.5.borrow().as_slice(), [VoiceAsk::Leave(session())]);
}

/// UI-10: below 900 px a held call is a strip in the bottom bar, between
/// the user bar and Direct; widening brings the panel back.
#[gpui::test]
fn the_narrow_layout_keeps_the_call_in_the_bottom_bar(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    assert!(vcx.debug_bounds("voice-strip").is_none(), "no call");
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(761), cx);
    });
    vcx.run_until_parked();
    let strip = bounds(&mut vcx, "voice-strip");
    let bar = bounds(&mut vcx, "user-bar");
    assert!(strip.left() >= bar.right(), "{strip:?} beside {bar:?}");
    assert!(strip.right() <= px(640.), "{strip:?} fits");
    bounds(&mut vcx, "voice-strip-secured");
    bounds(&mut vcx, "voice-strip-timer");
    click(&mut vcx, "voice-strip-leave");
    assert_eq!(sent.5.borrow().as_slice(), [VoiceAsk::Leave(session())]);

    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-strip").is_none());
    bounds(&mut vcx, "voice-panel");
}

/// UI-58: the top bar shows the ping once the call measured one.
#[gpui::test]
fn the_top_bar_shows_the_ping_of_a_call(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("call-ping").is_none(), "not measured yet");
    vcx.update(|_, cx| {
        let mut status = models.read(cx).voice.read(cx).status().clone();
        if let CallStatus::Held { media, .. } = &mut status {
            media.rtt_ms = Some(24);
        }
        models.update(cx, |m, cx| {
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    });
    vcx.run_until_parked();
    let ping = bounds(&mut vcx, "call-ping");
    let members = bounds(&mut vcx, "toggle-members");
    assert!(ping.right() < members.left(), "{ping:?} before {members:?}");
}

/// UI-57: a right click on someone in voice opens their volume: the slider
/// sets it, the switch mutes them here and keeps it, Reset goes back.
#[gpui::test]
fn the_volume_menu_turns_a_person_up_down_and_off(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, _models) = open_with_models(cx, size(px(1280.), px(720.)));
    let user = owncord_client::types::UserId::new(2).unwrap();
    let sound = |percent, muted| owncord_client::PeerSound {
        volume: owncord_client::types::PeerVolume::new(percent),
        muted,
    };
    let row = bounds(&mut vcx, "participant-2");
    let right_click = |vcx: &mut VisualTestContext| {
        vcx.simulate_mouse_down(row.center(), MouseButton::Right, Modifiers::default());
        vcx.simulate_mouse_up(row.center(), MouseButton::Right, Modifiers::default());
        vcx.run_until_parked();
    };
    let marks = |vcx: &mut VisualTestContext| vcx.debug_bounds("participant-mark");
    right_click(&mut vcx);
    let slider = bounds(&mut vcx, "volume-slider");
    vcx.simulate_click(
        gpui::point(slider.left() + slider.size.width * 0.7, slider.center().y),
        Modifiers::default(),
    );
    vcx.run_until_parked();
    assert_eq!(sent.24.borrow().get(&user), Some(&sound(140, false)));
    click(&mut vcx, "volume-mute");
    assert_eq!(sent.24.borrow().get(&user), Some(&sound(140, true)));
    assert!(marks(&mut vcx).is_some(), "marked on the row");
    click(&mut vcx, "volume-reset");
    assert_eq!(sent.24.borrow().get(&user), Some(&sound(100, false)));
    assert!(marks(&mut vcx).is_none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("volume-menu").is_none());
}

/// UI-59: a refused join asks for the channel's password; a wrong one is
/// said in the dialog, the right one closes it, and so does Escape.
#[gpui::test]
fn a_voice_channel_with_a_password_asks_for_it(cx: &mut TestAppContext) {
    use owncord_client::types::WsErrorCode;
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let lounge = ch(fixtures::LOUNGE);
    let refuse = |vcx: &mut VisualTestContext, code| {
        let said = vcx.update(|_, cx| {
            models.read(cx).voice.clone().update(cx, |v, cx| {
                cx.notify();
                v.join_refused(session(), lounge, code)
            })
        });
        vcx.run_until_parked();
        said
    };
    assert!(
        !refuse(&mut vcx, Some(WsErrorCode::ChannelFull)),
        "not about a password"
    );
    assert!(vcx.debug_bounds("voice-password").is_none());

    assert!(refuse(&mut vcx, Some(WsErrorCode::PasswordRequired)));
    assert!(vcx.debug_bounds("voice-password").is_some());
    vcx.simulate_keystrokes("enter");
    assert!(sent.23.borrow().is_empty(), "nothing typed, nothing sent");
    vcx.simulate_input("guess");
    vcx.simulate_keystrokes("enter enter");
    assert_eq!(*sent.23.borrow(), [(lounge, "guess".to_owned())], "once");
    for code in [
        Some(WsErrorCode::WrongPassword),
        Some(WsErrorCode::RateLimited),
        None,
    ] {
        assert!(refuse(&mut vcx, code), "{code:?}");
        assert!(vcx.debug_bounds("voice-password-error").is_some());
        click(&mut vcx, "voice-password-confirm");
        assert!(vcx.debug_bounds("voice-password-error").is_none());
    }
    assert_eq!(sent.23.borrow().len(), 4);
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::ZERO, cx);
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-password").is_none(), "joined");

    assert!(refuse(&mut vcx, Some(WsErrorCode::PasswordRequired)));
    assert!(vcx.debug_bounds("voice-password").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("voice-password").is_none());
    assert!(
        refuse(&mut vcx, Some(WsErrorCode::WrongPassword)),
        "late answer"
    );
    assert!(vcx.debug_bounds("voice-password").is_none(), "stays closed");
}

/// UI-14: the mic and deafen buttons send their controls; deafen also
/// mutes, and undeafen brings back the mute state from before (D-59).
#[gpui::test]
fn the_user_bar_mutes_and_deafens(cx: &mut TestAppContext) {
    use VoiceControl::{Deafen, Mute};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let controls = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let c = models.read(cx).voice.read(cx).controls();
            (c.muted(), c.deafened())
        })
    };
    click(&mut vcx, "user-mute");
    assert_eq!(controls(&mut vcx), (true, false));
    click(&mut vcx, "user-mute");
    assert_eq!(controls(&mut vcx), (false, false));
    // Two presses a second, as the server takes: a third is dropped.
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (false, false), "over the budget");
    let later = std::time::Instant::now() + std::time::Duration::from_secs(2);
    vcx.update(|_, cx| shell.update(cx, |s, _| s.set_clock(move || later)));
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (true, true));
    click(&mut vcx, "user-deafen");
    assert_eq!(controls(&mut vcx), (false, false));
    let asks: Vec<VoiceAsk> = sent.5.borrow().clone();
    assert_eq!(
        asks,
        [
            Mute(true),
            Mute(false),
            Deafen(true),
            Mute(true),
            Deafen(false),
            Mute(false)
        ]
        .map(VoiceAsk::Control)
    );
}

/// UI-14: a moderator's mute and deafen of the user in the call reach the
/// user bar: both buttons show off, say why, and do nothing.
#[gpui::test]
fn a_moderators_mute_and_deafen_lock_the_user_bar(cx: &mut TestAppContext) {
    use feat_chat::views::chrome::VoiceButton;
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, UserId, VoiceStateRow};
    use owncord_ui::{Key, kit::IconName};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        fixtures::call(&models, session(), std::time::Duration::from_secs(5), cx);
        let row = VoiceStateRow {
            channel_id: ch(fixtures::LOUNGE),
            user_id: UserId::new(1).unwrap(),
            muted: false,
            deafened: false,
            server_muted: true,
            server_deafened: true,
            camera: false,
            screenshare: false,
        };
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(50),
                    vec![DeltaKind::VoiceRosterChanged {
                        roster: std::sync::Arc::from(vec![row]),
                        resyncs: 0,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let buttons = vcx.update(|_, cx| shell.read(cx).voice_buttons(cx));
    assert_eq!(
        buttons.mic,
        VoiceButton {
            icon: IconName::MicOff,
            label: Key::MutedByModerator,
            disabled: true
        }
    );
    assert_eq!(
        buttons.deafen,
        VoiceButton {
            icon: IconName::HeadphoneOff,
            label: Key::DeafenedByModerator,
            disabled: true
        }
    );
    click(&mut vcx, "user-mute");
    click(&mut vcx, "user-deafen");
    assert!(sent.5.borrow().is_empty(), "{:?}", sent.5.borrow());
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

/// G-380: on Windows a press in the top bar comes through the caption hit
/// test, and one that propagates moves the window and loses the click. Every
/// control in the bar takes its press; empty bar still drags.
#[gpui::test]
fn top_bar_controls_take_the_press(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // The member toggle takes the press, and press plus release still click.
    assert!(vcx.debug_bounds("member-list").is_some());
    let at = bounds(&mut vcx, "toggle-members").center();
    assert!(
        !press(&mut vcx, at),
        "toggle-members lets the press through"
    );
    assert!(
        vcx.debug_bounds("member-list").is_none(),
        "click hid the list"
    );
    for name in ["search", "server-tab-0"] {
        let at = bounds(&mut vcx, name).center();
        assert!(!press(&mut vcx, at), "{name} lets the press through");
    }

    // Empty bar between the tabs and the search field.
    let tab = bounds(&mut vcx, "server-tab-0");
    let search = bounds(&mut vcx, "search");
    let gap = gpui::point((tab.right() + search.origin.x) / 2., tab.center().y);
    assert!(press(&mut vcx, gap), "empty bar keeps the drag");

    let (_, _, mut narrow) = open(cx, size(px(640.), px(480.)));
    let at = bounds(&mut narrow, "sidebar-menu").center();
    assert!(
        !press(&mut narrow, at),
        "sidebar-menu lets the press through"
    );
}

/// A jump flashes the message without changing its height, and the flash
/// ends on its own.
#[gpui::test]
fn a_jumped_to_message_flashes_then_fades(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let before = bounds(&mut vcx, "message-row-10");
    let target = fixtures::messages(fixtures::GENERAL, 12)[10]
        .server_id()
        .unwrap();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::JumpTarget {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        message: target,
                        landing: owncord_client::types::JumpLanding::Found,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let flash = bounds(&mut vcx, "jump-flash");
    let row = bounds(&mut vcx, "message-row-10");
    assert_eq!(
        row.size.height, before.size.height,
        "the flash keeps the height"
    );
    assert_eq!(flash.origin.y, row.origin.y);
    assert_eq!(flash.size.height, row.size.height);

    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(1500));
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-flash").is_none(),
        "the flash ends after 1.5 s"
    );
}

/// A jump the list cannot show leaves no mark behind for later.
#[gpui::test]
fn a_jump_the_list_cannot_show_leaves_no_mark(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageId, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let w = WindowKey(ch(fixtures::GENERAL));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::JumpTarget {
                        window: w,
                        message: MessageId::new(999).unwrap(),
                        landing: owncord_client::types::JumpLanding::Found,
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let mark = vcx.update(|_, cx| {
        models
            .read(cx)
            .open_window(w)
            .and_then(|win| win.read(cx).highlight())
    });
    assert_eq!(mark, None);
}

fn toast_texts(vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.update(|_, cx| {
        owncord_ui::toast::shown(cx)
            .into_iter()
            .map(|t| t.message)
            .collect()
    })
}

/// A jump to a deleted message and one whose history could not be read say
/// so, each in its own words; one that lands says nothing.
#[gpui::test]
fn a_jump_that_does_not_land_says_why(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, JumpLanding, MessageId, Rev, WindowKey};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let there = fixtures::messages(fixtures::GENERAL, 12)[10]
        .server_id()
        .unwrap();
    let gone = MessageId::new(999).unwrap();
    let mut answer = |rev, message, landing| {
        let kind = DeltaKind::JumpTarget {
            window: WindowKey(ch(fixtures::GENERAL)),
            message,
            landing,
        };
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
            });
        });
        vcx.run_until_parked();
        toast_texts(&mut vcx)
    };
    assert_eq!(answer(2, there, JumpLanding::Found), Vec::<String>::new());
    let gone_text = "That message no longer exists";
    assert_eq!(answer(3, gone, JumpLanding::Gone), [gone_text]);
    let failed_text = "Couldn't jump to that message";
    assert_eq!(
        answer(4, gone, JumpLanding::Failed),
        [gone_text, failed_text]
    );
}

/// A hit whose channel is gone by now stays put and says so.
#[gpui::test]
fn a_hit_in_a_channel_that_is_gone_says_so(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let before = open_channel(&shell, &mut vcx);
    let hits = vec![hit(100, 77, "old", 1, "The lobby link")];
    script(&sent, 0, Ok(fixtures::search_page(hits, None)));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-hit-0");
    assert_eq!(open_channel(&shell, &mut vcx), before);
    assert!(sent.19.borrow().is_empty(), "no jump asked for");
    assert_eq!(toast_texts(&mut vcx), ["That channel isn't available"]);
    bounds(&mut vcx, "search-panel");
}

/// UI-17: Log out in the status menu asks first, with Cancel focused;
/// Cancel and Escape both cancel; only the red button logs out, once.
#[gpui::test]
fn log_out_asks_first_with_cancel_focused(cx: &mut TestAppContext) {
    use owncord_client::types::UserId;

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers
                .update(cx, |s, _| s.set_user(session(), UserId::new(1).unwrap()));
        });
    });
    let click = |vcx: &mut VisualTestContext, name: &'static str| {
        let b = bounds(vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    let ask = |vcx: &mut VisualTestContext| {
        click(vcx, "user-identity");
        click(vcx, "log-out");
        assert!(vcx.debug_bounds("status-menu").is_none());
        bounds(vcx, "log-out-confirm");
    };
    let depth =
        |vcx: &mut VisualTestContext| usize::from(vcx.debug_bounds("log-out-confirm").is_some());

    ask(&mut vcx);
    let focused = vcx.update(|w, cx| shell.read(cx).confirm_cancel_focused(w, cx));
    assert_eq!(focused, Some(true), "Cancel has the focus");
    click(&mut vcx, "log-out-cancel");
    assert_eq!(depth(&mut vcx), 0);
    assert!(sent.6.borrow().is_empty());

    ask(&mut vcx);
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(depth(&mut vcx), 0);
    assert!(sent.6.borrow().is_empty());

    ask(&mut vcx);
    click(&mut vcx, "log-out-confirm");
    assert_eq!(depth(&mut vcx), 0);
    assert_eq!(sent.6.borrow().as_slice(), &[session()]);

    // A dialog about a session that ended closes with it.
    ask(&mut vcx);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.servers.update(cx, |s, cx| {
                s.session_ended(session());
                cx.notify();
            });
        });
    });
    vcx.run_until_parked();
    assert_eq!(depth(&mut vcx), 0);
}

/// Closing the dialog gives the focus to the composer (the menu click
/// took it away), so typing and the shell's keys work again.
#[gpui::test]
fn the_focus_comes_back_after_the_log_out_dialog(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let focused = |vcx: &mut VisualTestContext| {
        vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
    };
    assert!(focused(&mut vcx), "a fresh session focuses the composer");
    let b = bounds(&mut vcx, "user-identity");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let b = bounds(&mut vcx, "log-out");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(focused(&mut vcx));
}

/// The user bar's gear opens the settings window.
#[gpui::test]
fn the_user_bar_gear_opens_settings(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let b = bounds(&mut vcx, "user-settings");
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    let open = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings());
    assert!(open.is_some());
}

/// The status menu's Edit profile opens Settings on Account (UI-16).
#[gpui::test]
fn edit_profile_in_the_status_menu_opens_account(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    for name in ["user-identity", "edit-profile"] {
        let b = bounds(&mut vcx, name);
        vcx.simulate_click(b.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("status-menu").is_none());
    let open = vcx.update(|_, cx| models.read(cx).navigator.read(cx).settings());
    assert_eq!(open, Some(owncord_viewmodel::SettingsTab::Account));
}

/// Link previews the server built show under their message once the server
/// says it builds them (UI-20): a page card and a YouTube card; a server
/// that stops building them shows none.
#[gpui::test]
fn server_link_cards_show_under_their_message(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, ImageHash, LinkCards, LinkPreview, LinkPreviewImage, Rev,
        ServerPolicies,
    };

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("look https://blog.example.org/a and https://youtu.be/abc123");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    let card = |url: &str, title: &str| LinkPreview {
        url: url.into(),
        title: Some(title.into()),
        description: None,
        site_name: None,
        image: Some(LinkPreviewImage {
            hash: ImageHash::parse(&"c".repeat(64)).unwrap(),
            width: 640,
            height: 360,
        }),
    };
    row.link_cards = LinkCards {
        version: Arc::from("t"),
        cards: Arc::new([
            card("https://blog.example.org/a", "A post"),
            card("https://youtu.be/abc123", "A video"),
        ]),
    };
    let policies = |on: bool| {
        let mut p = ServerPolicies::default();
        p.link_cards = on;
        DeltaKind::PoliciesChanged {
            policies: Arc::new(p),
        }
    };
    let apply = |vcx: &mut VisualTestContext, rev: u64, deltas: Vec<DeltaKind>| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), deltas), cx);
            });
        });
        vcx.run_until_parked();
    };
    apply(
        &mut vcx,
        2,
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: vec![Arc::new(row)],
        }],
    );
    assert!(
        vcx.debug_bounds("link-card-12-0").is_none(),
        "no cards before the server says it builds them"
    );
    let plain = bounds(&mut vcx, "message-row-12").size.height;
    apply(&mut vcx, 3, vec![policies(true)]);
    let card = bounds(&mut vcx, "link-card-12-0");
    let with_cards = bounds(&mut vcx, "message-row-12");
    assert!(with_cards.size.height > plain, "the row is measured again");
    assert!(
        with_cards.contains(&card.origin),
        "the card is inside its row"
    );
    assert!(vcx.debug_bounds("video-link-play-12-1").is_some());
    apply(&mut vcx, 4, vec![policies(false)]);
    assert!(vcx.debug_bounds("link-card-12-0").is_none());
}

/// A session with no saved server key still shows its server's cards: a
/// link that needs consent (here one whose card holds only an image) is
/// skipped on its own, not with every embed after it.
#[gpui::test]
fn a_session_without_a_server_key_keeps_its_server_cards(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{
        DeltaGroup, DeltaKind, ImageHash, LinkCards, LinkPreview, LinkPreviewImage, Rev,
        ServerPolicies,
    };

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("see https://pics.example/p and https://blog.example.org/a");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    let image = Some(LinkPreviewImage {
        hash: ImageHash::parse(&"c".repeat(64)).unwrap(),
        width: 640,
        height: 360,
    });
    row.link_cards = LinkCards {
        version: Arc::from("t"),
        cards: Arc::new([
            LinkPreview {
                url: "https://pics.example/p".into(),
                title: None,
                description: None,
                site_name: None,
                image: image.clone(),
            },
            LinkPreview {
                url: "https://blog.example.org/a".into(),
                title: Some("A post".into()),
                description: None,
                site_name: None,
                image,
            },
        ]),
    };
    let mut policies = ServerPolicies::default();
    policies.link_cards = true;
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.session_ended(session());
            cx.notify();
        });
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![
                        DeltaKind::PoliciesChanged {
                            policies: Arc::new(policies),
                        },
                        DeltaKind::MessagesAppended {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            rows: vec![Arc::new(row)],
                        },
                    ],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("message-row-12").is_some());
    assert!(vcx.debug_bounds("external-load-12-0").is_none(), "no key");
    assert!(
        vcx.debug_bounds("link-card-12-1").is_some(),
        "the server card still shows"
    );
}

/// Opens the shell with two messages that link images on another site
/// (rows 12 and 13), and the server saved with no choice for such content.
fn with_image_links(
    cx: &mut TestAppContext,
) -> (
    Entity<ServerShell>,
    VisualTestContext,
    Arc<owncord_client::ProfileStore>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    let p = Arc::clone(&profiles);
    vcx.update(|_, cx| feat_chat::init_external_content(p, cx));
    let mut texts = vec!["hello"; 12];
    texts.push("look https://i.example.net/cat.png");
    texts.push("and https://i.example.net/dog.png");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::clone(&rows[12]), Arc::clone(&rows[13])],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (shell, vcx, profiles)
}

/// A link to an image on another site shows only its Load button (UI-21).
/// The first press asks how this server treats such content, with Cancel
/// focused; Cancel loads nothing and asks again next time; "Ask each time"
/// lets only that item load, and from then on each press loads its own item
/// without asking.
#[gpui::test]
fn image_links_from_other_sites_wait_for_consent(cx: &mut TestAppContext) {
    use owncord_client::ExternalChoice;

    let (shell, mut vcx, profiles) = with_image_links(cx);
    let key = "chat.example:8443";
    assert!(vcx.debug_bounds("external-load-12-0").is_some());
    assert!(vcx.debug_bounds("external-load-13-0").is_some());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());

    click(&mut vcx, "external-load-12-0");
    assert!(vcx.debug_bounds("external-consent-dialog").is_some());
    let focused = vcx.update(|w, cx| shell.read(cx).consent_cancel_focused(w, cx));
    assert_eq!(focused, Some(true), "Cancel has the focus");
    click(&mut vcx, "external-consent-cancel");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert_eq!(
        profiles.external_content(key),
        None,
        "Cancel changes nothing"
    );

    click(&mut vcx, "external-load-12-0");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert_eq!(profiles.external_content(key), None, "Escape is Cancel");

    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-ask");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert_eq!(profiles.external_content(key), Some(ExternalChoice::Ask));
    assert!(vcx.debug_bounds("external-image-12-0").is_some());
    assert!(vcx.debug_bounds("external-load-12-0").is_none());
    assert!(
        vcx.debug_bounds("external-load-13-0").is_some(),
        "only the pressed item loads"
    );

    click(&mut vcx, "external-load-13-0");
    assert!(
        vcx.debug_bounds("external-consent-dialog").is_none(),
        "the server's choice is made: no second question"
    );
    assert!(vcx.debug_bounds("external-image-13-0").is_some());
}

/// Edge case 2 for content from other sites (D-210): choosing "Load
/// automatically" while several items are concealed redraws every row, so
/// all of them load, not only the one whose button was pressed.
#[gpui::test]
fn choosing_auto_loads_every_concealed_item_on_the_server(cx: &mut TestAppContext) {
    use owncord_client::ExternalChoice;

    let (_, mut vcx, profiles) = with_image_links(cx);
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert_eq!(
        profiles.external_content("chat.example:8443"),
        Some(ExternalChoice::Auto)
    );
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    for (load, image) in [
        ("external-load-12-0", "external-image-12-0"),
        ("external-load-13-0", "external-image-13-0"),
    ] {
        assert!(vcx.debug_bounds(load).is_none(), "{load}");
        assert!(vcx.debug_bounds(image).is_some(), "{image}");
    }
    let picture = bounds(&mut vcx, "external-image-13-0");
    assert_eq!(
        (picture.size.width, picture.size.height),
        (px(320.), px(240.)),
        "a picture of unknown size reserves 320 x 240 until it decodes"
    );
    let row = bounds(&mut vcx, "message-row-13");
    assert!(
        row.size.height < picture.size.height + px(80.),
        "the row is as tall as its picture (G-454): {row:?}"
    );
}

/// Taking the consent back conceals every item again and the next press asks
/// anew, also after "Load automatically"; pictures turned off leave the link
/// as text only, and turned on again they wait for consent.
#[gpui::test]
fn taking_the_consent_back_conceals_everything_again(cx: &mut TestAppContext) {
    use feat_chat::{ExternalContent, set_shown_embeds};
    use owncord_viewmodel::embeds::EmbedKinds;

    let (_, mut vcx, profiles) = with_image_links(cx);
    let change = |vcx: &mut VisualTestContext, f: fn(&mut gpui::App)| {
        vcx.update(|window, cx| {
            f(cx);
            window.refresh();
        });
        vcx.run_until_parked();
    };
    vcx.update(|_, cx| set_shown_embeds(EmbedKinds::default(), cx));
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert!(vcx.debug_bounds("external-image-13-0").is_some());

    change(&mut vcx, ExternalContent::reset_all);
    assert_eq!(profiles.external_content("chat.example:8443"), None);
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    click(&mut vcx, "external-load-12-0");
    assert!(vcx.debug_bounds("external-consent-dialog").is_some());
    click(&mut vcx, "external-consent-ask");
    assert!(vcx.debug_bounds("external-image-12-0").is_some());

    change(&mut vcx, |cx| {
        let kinds = EmbedKinds {
            images: false,
            ..EmbedKinds::default()
        };
        set_shown_embeds(kinds, cx);
    });
    for gone in ["external-image-12-0", "external-load-13-0"] {
        assert!(vcx.debug_bounds(gone).is_none(), "{gone}");
    }
    change(&mut vcx, |cx| set_shown_embeds(EmbedKinds::default(), cx));
    assert!(vcx.debug_bounds("external-load-12-0").is_some());
}

/// A fake broker for links on a server without cards: a page with a
/// title, a page with no usable metadata, a YouTube oEmbed answer, a site
/// that is unreachable while `down`, and one the broker refuses.
#[derive(Default)]
struct Sites {
    /// Preview fetches, by URL.
    previews: std::sync::Mutex<Vec<String>>,
    down: std::sync::atomic::AtomicBool,
}

impl Sites {
    fn fetched(&self, host: &str) -> usize {
        (self.previews.lock().unwrap().iter())
            .filter(|u| u.contains(host))
            .count()
    }
}

impl owncord_client::images::MediaFetch for Sites {
    fn fetch(
        &self,
        _: SessionId,
        _: String,
        _: u64,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::MediaReply, owncord_client::images::TransportError>,
    > {
        Box::pin(async { Err(owncord_client::images::TransportError::Closed) })
    }

    fn preview(
        &self,
        _: SessionId,
        url: Arc<str>,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::SitePreview, owncord_client::images::ExternalFailure>,
    > {
        use owncord_client::images::{ExternalFailure, SitePreview};
        self.previews.lock().unwrap().push(url.to_string());
        let down = self.down.load(std::sync::atomic::Ordering::SeqCst);
        if url.contains("blocked.example.org") {
            return Box::pin(async { Err(ExternalFailure::BlockedDestination) });
        }
        if down && url.contains("down.example.org") {
            return Box::pin(async { Err(ExternalFailure::Unavailable) });
        }
        let title = if url.contains("blog.example.org") || url.contains("down.example.org") {
            Some("A post".to_owned())
        } else if url.contains("/oembed?") {
            Some("A video".to_owned())
        } else {
            None
        };
        Box::pin(async move {
            Ok(SitePreview {
                title,
                ..SitePreview::default()
            })
        })
    }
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

/// Opens the shell on a server without link cards, saved with no choice
/// for content from other sites, with `texts` as rows 12 onwards and the
/// [`Sites`] fake behind the broker.
fn with_site_links(
    cx: &mut TestAppContext,
    texts: &[&str],
) -> (
    Arc<Sites>,
    VisualTestContext,
    Arc<owncord_client::ProfileStore>,
) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let sites = Arc::new(Sites::default());
    let fetch = Arc::clone(&sites) as Arc<dyn owncord_client::images::MediaFetch>;
    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        feat_chat::init_pictures(fetch, cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    let p = Arc::clone(&profiles);
    vcx.update(|_, cx| feat_chat::init_external_content(p, cx));
    let mut all = vec!["hello"; 12];
    all.extend_from_slice(texts);
    let rows = fixtures::messages_with(fixtures::GENERAL, &all);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: rows[12..].to_vec(),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (sites, vcx, profiles)
}

/// On a server that builds no link cards (UI-20, UI-21, D-211), a page
/// link, a page without metadata and a YouTube link each show only their
/// Load button. Once admitted, the page shows its card from the site, the
/// video its card with the oEmbed title; the empty page draws nothing,
/// leaves no button, and is fetched once however often its row redraws.
#[gpui::test]
fn links_on_a_server_without_cards_wait_for_consent_then_show_their_cards(cx: &mut TestAppContext) {
    use owncord_bridge::Tokio;
    use owncord_client::ExternalChoice;

    let texts = [
        "read https://blog.example.org/a",
        "and https://empty.example.org/",
        "watch https://youtu.be/abc123",
    ];
    let (sites, mut vcx, profiles) = with_site_links(cx, &texts);
    for row in 12..15 {
        let name: &'static str = format!("external-load-{row}-0").leak();
        assert!(vcx.debug_bounds(name).is_some(), "{name}");
    }
    assert!(vcx.debug_bounds("link-card-12-0").is_none());
    assert!(sites.previews.lock().unwrap().is_empty(), "nothing fetched");

    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-ask");
    assert_eq!(
        profiles.external_content("chat.example:8443"),
        Some(ExternalChoice::Ask)
    );
    assert!(drawn_soon(&mut vcx, "link-card-12-0"), "the card shows");
    assert!(vcx.debug_bounds("external-load-12-0").is_none());
    assert!(
        vcx.debug_bounds("external-load-13-0").is_some(),
        "only the pressed link loads"
    );

    click(&mut vcx, "external-load-13-0");
    assert!(!drawn_soon(&mut vcx, "link-card-13-0"), "nothing to show");
    assert!(
        vcx.debug_bounds("external-load-13-0").is_none(),
        "no button"
    );
    assert_eq!(
        sites.fetched("empty.example.org"),
        1,
        "fetched once, not on every frame"
    );

    click(&mut vcx, "external-load-14-0");
    assert!(drawn_soon(&mut vcx, "video-link-14-0"));
    assert!(vcx.debug_bounds("video-link-play-14-0").is_some());
    assert!(
        (sites.previews.lock().unwrap().iter()).any(|u| u
            == "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v=abc123&format=json"),
        "the title comes from YouTube's oEmbed answer"
    );
    assert_eq!(sites.fetched("empty.example.org"), 1);
    vcx.update(|_, cx| {
        Tokio::shutdown(cx, std::time::Duration::from_secs(1));
    });
}

/// A page preview that failed shows as in the current client: the host,
/// "Preview unavailable", and Retry only when the site could not be reached.
/// The failure is not fetched again on redraws; Retry fetches it exactly
/// once more, and the card shows.
#[gpui::test]
fn a_failed_site_preview_shows_its_host_and_retries_once(cx: &mut TestAppContext) {
    use owncord_bridge::Tokio;
    use std::sync::atomic::Ordering;

    let texts = [
        "see https://down.example.org/",
        "and https://blocked.example.org/",
    ];
    let (sites, mut vcx, _) = with_site_links(cx, &texts);
    sites.down.store(true, Ordering::SeqCst);
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert!(drawn_soon(&mut vcx, "link-failed-12-0"));
    assert!(vcx.debug_bounds("link-retry-12-0").is_some());
    assert!(drawn_soon(&mut vcx, "link-failed-13-0"));
    assert!(
        vcx.debug_bounds("link-retry-13-0").is_none(),
        "a refusal is final"
    );
    for _ in 0..5 {
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(sites.fetched("down.example.org"), 1, "no refetch loop");

    sites.down.store(false, Ordering::SeqCst);
    click(&mut vcx, "link-retry-12-0");
    assert!(drawn_soon(&mut vcx, "link-card-12-0"));
    assert!(vcx.debug_bounds("link-failed-12-0").is_none());
    for _ in 0..5 {
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(sites.fetched("down.example.org"), 2, "one more fetch");
    assert_eq!(sites.fetched("blocked.example.org"), 1);
    vcx.update(|_, cx| {
        Tokio::shutdown(cx, std::time::Duration::from_secs(1));
    });
}

/// A single picture's row is measured as tall as the picture's box, not as
/// a picture as wide as the column (G-454).
#[gpui::test]
fn a_single_picture_row_is_as_tall_as_its_picture(cx: &mut TestAppContext) {
    use owncord_client::types::{Attachment, DeltaGroup, DeltaKind, Rev};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("a picture");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    row.attachments = Arc::from(vec![Attachment {
        id: "a1".into(),
        filename: "a.png".into(),
        size: 5,
        mime_type: Some("image/png".into()),
        url: None,
        width: Some(800),
        height: Some(600),
    }]);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::new(row)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let row = bounds(&mut vcx, "message-row-12");
    // 800 x 600 fits 420 x 315; the text line and padding add under 80 px.
    assert!(row.size.height < px(315. + 80.), "{row:?}");
    assert!(row.size.height > px(315.), "{row:?}");
}

fn rows(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<Vec<String>> {
    vcx.read_entity(shell, |s, cx| s.message_box().read(cx).autocomplete_rows())
}

/// `@` lists members; Tab puts the pick in place of the token, and the send
/// carries the member's id token (UI-30).
#[gpui::test]
fn the_at_list_picks_a_member_and_sends_its_id(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));
    assert!(vcx.debug_bounds("autocomplete-0").is_some());
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_input("and @foxy");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.0.borrow().last().map(|(_, _, t)| t.clone());
    assert_eq!(last.as_deref(), Some("hey <@2> and @foxy"));
}

/// Down moves the highlight, Escape closes the list until the token
/// changes, and `#` lists channels; Enter picks rather than sends.
#[gpui::test]
fn the_list_moves_closes_and_completes_channels(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("@");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx).map(|r| r.len()), Some(5));
    vcx.simulate_keystrokes("down down up");
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.message_box().read(cx).autocomplete_pick()),
        Some(1)
    );
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_input("o");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None, "same token, still closed");
    vcx.simulate_input(" #gen");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["#general".to_owned()]));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "@o #general ");
    assert!(sent.0.borrow().is_empty());
}

/// A pick after the caret left the token puts nothing in; `:` lists emoji.
#[gpui::test]
fn a_pick_away_from_the_token_does_nothing(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hi @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi @fo");
    assert_eq!(rows(&shell, &mut vcx), None);

    // With no list, Tab moved on to the next control.
    vcx.update(|window, cx| shell.read(cx).composer().clone().focus(window, cx));
    vcx.simulate_keystrokes("end");
    vcx.simulate_input(" :thumbsu");
    vcx.run_until_parked();
    assert_eq!(
        rows(&shell, &mut vcx)
            .and_then(|r| r.first().cloned())
            .as_deref(),
        Some("👍")
    );
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi @fo 👍 ");
}

/// A channel switch closes the list, and its draft's token opens it again
/// on the way back; keys of a composing input method are left alone.
#[gpui::test]
fn the_list_follows_the_channel_and_leaves_ime_keys(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    assert!(rows(&shell, &mut vcx).is_some());
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_keystrokes("down");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(fixtures::GENERAL), cx)));
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));

    // Keys of a composing input method do not move the list.
    vcx.simulate_input(" @");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx).map(|r| r.len()), Some(5));
    preedit(&shell, &mut vcx, "ｘ", 1);
    vcx.simulate_keystrokes("down");
    assert_eq!(
        vcx.read_entity(&shell, |s, cx| s.message_box().read(cx).autocomplete_pick()),
        Some(0)
    );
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

/// Where the viewer may not post, the box takes nothing and says why; what
/// was typed stays, with the reason above it, and goes out once they may.
#[gpui::test]
fn a_box_where_the_viewer_may_not_post_is_locked(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let placeholder = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| s.composer().placeholder(cx).to_string())
    };
    let open_text = placeholder(&mut vcx);
    vcx.simulate_input("half");
    posting(&models, &mut vcx, 2, (false, true), None);
    assert_eq!(
        placeholder(&mut vcx),
        "You don't have permission to send messages here"
    );
    assert!(vcx.debug_bounds("posting-reason").is_some());
    vcx.simulate_input("x");
    vcx.simulate_keystrokes("enter");
    assert_eq!(composer_text(&shell, &mut vcx), "half");
    assert!(sent.0.borrow().is_empty());

    // Another channel is open, and the draft comes back into the locked box.
    vcx.simulate_keystrokes("alt-down");
    vcx.simulate_input("elsewhere");
    assert_eq!(composer_text(&shell, &mut vcx), "elsewhere");
    vcx.simulate_keystrokes("alt-up");
    assert_eq!(composer_text(&shell, &mut vcx), "half");
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "half");

    posting(&models, &mut vcx, 3, (true, true), None);
    assert_eq!(placeholder(&mut vcx), open_text);
    assert!(vcx.debug_bounds("posting-reason").is_none());
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().last().cloned(),
        Some((session(), ch(1), "half".to_owned()))
    );
}

/// A timeout locks the thread's box as well, which follows its channel, and
/// both say when it ends.
#[gpui::test]
fn a_timeout_locks_the_thread_too(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    let until = 4_102_444_800_000; // 2100-01-01 00:00 UTC
    posting(&models, &mut vcx, 3, (false, false), Some(until));
    let texts = vcx.read_entity(&shell, |s, cx| {
        let thread = s.thread_panel().read(cx).composer().placeholder(cx);
        [s.composer().placeholder(cx), thread]
    });
    for t in texts {
        assert_eq!(t, "You can't send messages until 2100-01-01 00:00");
    }
    vcx.simulate_input("gg");
    vcx.simulate_keystrokes("enter");
    assert!(sent.0.borrow().is_empty());
    // Over, and the server says so.
    posting(&models, &mut vcx, 4, (true, true), None);
    vcx.simulate_input("gg");
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().len(), 1);
}

/// The starter's chip opens the thread in place of the members: the
/// starter and its reply count on top, Follow sends the follow, Enter
/// sends to the thread and Escape closes it (UI-31).
#[gpui::test]
fn a_thread_chip_opens_the_thread_which_follows_and_sends_to_it(cx: &mut TestAppContext) {
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    assert!(vcx.debug_bounds("thread-chip-3").is_some());
    click(&mut vcx, "thread-chip-3");
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert!(vcx.debug_bounds("thread-panel").is_some());
    assert!(vcx.debug_bounds("member-list").is_none(), "in its place");
    assert!(vcx.debug_bounds("thread-starter").is_some());
    assert!(vcx.debug_bounds("thread-count").is_some());

    click(&mut vcx, "thread-follow");
    assert!(matches!(
        sent.14.borrow().as_slice(),
        [ThreadAction::Follow { thread, follow: true }] if *thread == ch(50)
    ));

    vcx.simulate_input("gg");
    assert_eq!(sent.16.borrow().as_slice(), [ch(50), ch(50)]);
    vcx.simulate_keystrokes("enter");
    assert_eq!(
        sent.0.borrow().last().cloned(),
        Some((session(), ch(50), "gg".to_owned()))
    );

    let composer = vcx.read_entity(&shell, |s, cx| s.thread_panel().read(cx).composer().clone());
    vcx.update(|window, cx| composer.simulate_preedit("ka", 2, window, cx));
    vcx.simulate_keystrokes("escape");
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "an input method's Escape only ends the composition"
    );

    vcx.simulate_keystrokes("escape");
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("thread-panel").is_none());
    assert!(
        vcx.debug_bounds("member-list").is_some(),
        "the members are back"
    );
    vcx.simulate_input("x");
    assert!(
        composer_text(&shell, &mut vcx).ends_with('x'),
        "the main composer has the focus back"
    );
}

/// Leaving the channel closes the thread and keeps what was typed in it
/// for the next time it opens; a thread deleted while open closes it.
#[gpui::test]
fn a_thread_closes_with_its_channel_keeps_its_draft_and_goes_when_deleted(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    vcx.simulate_input("half");
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(thread_shown(&shell, &mut vcx), None, "its channel was left");
    assert!(vcx.debug_bounds("thread-panel").is_none());
    let draft = vcx.read_entity(&models, |m, cx| {
        m.drafts
            .read(cx)
            .get(owncord_viewmodel::DraftKey {
                session: session(),
                channel: ch(50),
            })
            .to_owned()
    });
    assert_eq!(draft, "half");

    vcx.simulate_keystrokes("alt-up");
    click(&mut vcx, "thread-chip-3");
    let text = vcx.read_entity(&shell, |s, cx| {
        s.thread_panel().read(cx).composer().value(cx).to_string()
    });
    assert_eq!(text, "half", "the draft came back");

    thread_delta(&models, &mut vcx, 3, Vec::new());
    assert_eq!(thread_shown(&shell, &mut vcx), None, "deleted");
    assert!(vcx.debug_bounds("thread-chip-3").is_none());
    assert!(vcx.debug_bounds("member-list").is_some());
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

/// A letter runs its entry of the open message menu and closes it, and
/// types nothing; with no menu open the same letter is only text.
#[gpui::test]
fn letter_keys_run_the_open_message_menu(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "message-row-9");
    assert!(vcx.debug_bounds("menu-key-R").is_some(), "the key is shown");
    vcx.simulate_keystrokes("r");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-ping").is_some(), "Reply ran");
    assert!(vcx.debug_bounds("menu-key-R").is_none(), "the menu closed");
    assert_eq!(composer_text(&shell, &mut vcx), "", "nothing typed");

    vcx.simulate_input("r");
    assert_eq!(composer_text(&shell, &mut vcx), "r", "a letter again");

    // Pin moves no focus: it returns to the composer.
    right_click(&mut vcx, "message-row-9");
    vcx.simulate_keystrokes("p");
    vcx.run_until_parked();
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            row_id(9),
            MessageAction::Pin { pinned: true }
        )]
    );
    vcx.simulate_input("s");
    assert_eq!(composer_text(&shell, &mut vcx), "rs");

    right_click(&mut vcx, "message-row-9");
    vcx.simulate_keystrokes("u");
    vcx.run_until_parked();
    assert_eq!(
        sent.7.borrow().last(),
        Some(&(ch(fixtures::GENERAL), row_id(9), MessageAction::MarkUnread))
    );
}

/// A right click on a link offers the link first; Alt+click on a message
/// marks it unread, except on something that a click acts on.
#[gpui::test]
fn a_link_has_its_own_menu_rows_and_alt_click_marks_unread(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let texts = ["plain words", "https://example.com/a/long/address and more"];
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let snapshot = DeltaKind::WindowSnapshot {
                window: WindowKey(ch(fixtures::GENERAL)),
                rev: Rev(9),
                rows: fixtures::messages_with(fixtures::GENERAL, &texts),
                stale: false,
            };
            m.apply_group(DeltaGroup::new(session(), Rev(9), vec![snapshot]), cx);
        });
    });
    vcx.run_until_parked();
    let press = |vcx: &mut VisualTestContext, at, button, modifiers| {
        vcx.simulate_mouse_down(at, button, modifiers);
        vcx.simulate_mouse_up(at, button, modifiers);
        vcx.run_until_parked();
    };
    let row = bounds(&mut vcx, "message-row-1");
    // A follow-up row starts with its text, and the text with the link.
    let link = gpui::point(row.left() + px(100.), row.top() + px(12.));
    let copied = |vcx: &mut VisualTestContext| vcx.read_from_clipboard().and_then(|c| c.text());

    press(
        &mut vcx,
        link,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(
        copied(&mut vcx).as_deref(),
        Some("https://example.com/a/long/address")
    );
    press(
        &mut vcx,
        link,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down down enter");
    vcx.run_until_parked();
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://example.com/a/long/address")
    );

    // Beside the link the menu starts with Add Reaction as always.
    let beside = gpui::point(row.right() - px(300.), link.y);
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Right,
        gpui::Modifiers::none(),
    );
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();

    press(
        &mut vcx,
        link,
        gpui::MouseButton::Left,
        gpui::Modifiers::alt(),
    );
    assert!(sent.7.borrow().is_empty(), "the link's own click");
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Left,
        gpui::Modifiers::none(),
    );
    assert!(sent.7.borrow().is_empty(), "a plain click");
    press(
        &mut vcx,
        beside,
        gpui::MouseButton::Left,
        gpui::Modifiers::alt(),
    );
    let first = fixtures::messages_with(fixtures::GENERAL, &texts)[1].server_id();
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            first.unwrap(),
            MessageAction::MarkUnread
        )]
    );
}

/// The emoji button types a pick at the caret and gives the focus back;
/// Shift keeps the picker open, and a second press on the button closes it.
/// A typed shortcode goes out as its emoji once the server's own are known.
#[gpui::test]
fn the_message_box_types_emoji(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("ab");
    vcx.simulate_keystrokes("left");
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    vcx.simulate_input("eyes");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("emoji-picker").is_none());
    assert_eq!(composer_text(&shell, &mut vcx), "a\u{1F440}b");
    vcx.simulate_input("c");
    assert_eq!(composer_text(&shell, &mut vcx), "a\u{1F440}cb");
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_some());
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("emoji-picker").is_none());

    let send = |vcx: &mut VisualTestContext, text: &str| {
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.composer().set_value("", window, cx);
                s.composer().insert(text, window, cx);
                s.send(window, cx);
            });
        });
        vcx.run_until_parked();
        sent.0.borrow().last().map(|s| s.2.clone())
    };
    assert_eq!(send(&mut vcx, "hi :joy:").as_deref(), Some("hi :joy:"));
    set_emoji(&models, &mut vcx, 2, &[(1, "party")]);
    assert_eq!(
        send(&mut vcx, "hi :joy: :party: `:joy:`").as_deref(),
        Some("hi \u{1F602} :party: `:joy:`")
    );
}

/// Ctrl+B, Ctrl+I and Ctrl+U put markers around the selection and take
/// them off again; with nothing selected typing goes on between them.
#[gpui::test]
fn format_keys_wrap_the_selection(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("caf\u{e9} ok");
    vcx.simulate_keystrokes("shift-left shift-left secondary-b");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} **ok**");
    vcx.simulate_keystrokes("secondary-b");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} ok");
    vcx.simulate_keystrokes("end secondary-u");
    vcx.simulate_input("x");
    assert_eq!(composer_text(&shell, &mut vcx), "caf\u{e9} ok__x__");
}

/// The message being replied to is marked, and the reply bar closes when
/// that message is deleted, but not when another one is.
#[gpui::test]
fn the_reply_bar_closes_when_its_message_is_deleted(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev, WindowKey};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let delete = |vcx: &mut VisualTestContext, rev: u64, n: usize| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::MessageRemoved {
                            window: WindowKey(ch(fixtures::GENERAL)),
                            key: MessageKey::Server(row_id(n)),
                        }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    let menu = message_menu(&shell, &mut vcx, 9);
    pick(&mut vcx, &menu, "Reply");
    assert!(vcx.debug_bounds("reply-target").is_some());
    delete(&mut vcx, 2, 8);
    assert!(vcx.debug_bounds("reply-bar").is_some(), "another message");
    delete(&mut vcx, 3, 9);
    assert!(vcx.debug_bounds("reply-bar").is_none());

    // A reply comes back with its draft, unless its message went meanwhile.
    let menu = message_menu(&shell, &mut vcx, 7);
    pick(&mut vcx, &menu, "Reply");
    vcx.simulate_input("hi");
    vcx.simulate_keystrokes("alt-down");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_none());
    vcx.simulate_keystrokes("alt-up");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_some());
    vcx.simulate_keystrokes("alt-down");
    delete(&mut vcx, 4, 7);
    vcx.simulate_keystrokes("alt-up");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hi");
    assert!(vcx.debug_bounds("reply-bar").is_none());
}

/// A reply to the viewer's own message, a webhook's or an imported one
/// mentions nobody: the bar has no @ toggle and the reply asks for no ping.
#[gpui::test]
fn a_reply_to_nobody_mentionable_has_no_toggle(cx: &mut TestAppContext) {
    use owncord_client::types::Byline;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let me = vcx
        .read_entity(&models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let mut own = (*fixtures::messages(fixtures::GENERAL, 12)[9]).clone();
    own.author = me;
    let mut hook = own.clone();
    hook.author = owncord_client::types::UserId::new(77).unwrap();
    hook.byline = Byline::Webhook { avatar_id: None };
    for row in [own, hook] {
        vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&row, window, cx)));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("reply-bar").is_some());
        assert!(vcx.debug_bounds("reply-ping").is_none());
        vcx.simulate_input("hi");
        vcx.simulate_keystrokes("enter");
        assert!(!sent.9.borrow().last().unwrap().2.ping);
    }
}

/// Copy Message Link puts the link on the clipboard, in the form a pasted
/// link is read in.
#[gpui::test]
fn copy_message_link_copies_a_link_the_chat_reads(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Copy Message Link");
    let link = vcx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .unwrap();
    assert_eq!(
        link,
        format!(
            "owncord://message/{}/{}",
            fixtures::GENERAL,
            row_id(3).get()
        )
    );
}

/// Create Thread is offered only where the server has threads; its dialog
/// starts with the message's first line as the name, sends the create on
/// Enter and opens the thread once it arrives, even when the answer comes
/// first (UI-31).
#[gpui::test]
fn create_thread_names_it_from_the_message_and_opens_it(cx: &mut TestAppContext) {
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(
        !has(&message_menu(&shell, &mut vcx, 3), "Create Thread"),
        "the server has no threads"
    );
    threads_on(&models, &mut vcx, 2);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Create Thread");
    assert!(vcx.debug_bounds("create-thread").is_some());

    vcx.simulate_keystrokes("enter");
    let first = fixtures::messages(fixtures::GENERAL, 12)[3]
        .content
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap()
        .trim()
        .to_owned();
    assert!(matches!(
        sent.14.borrow().as_slice(),
        [ThreadAction::Create { channel, message, name, auto_archive_minutes: None }]
            if *channel == ch(fixtures::GENERAL) && *message == row_id(3) && *name == first
    ));
    assert!(
        vcx.debug_bounds("create-thread").is_none(),
        "closed on success"
    );
    assert_eq!(thread_shown(&shell, &mut vcx), None, "not here yet");

    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "opened on arrival"
    );
    let mut started = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    started.thread = Some(ch(50));
    let (weak, started) = (shell.downgrade(), Arc::new(started));
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &started, cx));
    assert!(!has(&menu, "Create Thread"), "one thread per message");
}

/// Copy Text puts the message on the clipboard and says so.
#[gpui::test]
fn copy_text_copies_and_says_so(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Copy Text");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert!(copied.is_some_and(|text| !text.is_empty()));
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].message, "Copied");

    // Somebody named in the message comes out by name.
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    row.content = Arc::from("hey <@2>, **look** <@999>");
    let (row, weak) = (Arc::new(row), shell.downgrade());
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &row, cx));
    pick(&mut vcx, &menu, "Copy Text");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("hey @fox, **look** <@999>"));
}

/// A refused create keeps the dialog, the name and says why; an empty name
/// is never sent; a thread someone else started first opens instead.
#[gpui::test]
fn a_refused_create_says_why_and_a_lost_race_opens_the_winner(cx: &mut TestAppContext) {
    use owncord_client::types::{ActionOutcome, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Create Thread");
    vcx.simulate_keystrokes("ctrl-a backspace");
    click(&mut vcx, "create-thread-confirm");
    assert!(vcx.debug_bounds("create-thread-error").is_some(), "no name");
    assert!(sent.14.borrow().is_empty(), "nothing sent");

    vcx.simulate_input("plans");
    assert!(
        vcx.debug_bounds("create-thread-error").is_none(),
        "typing clears it"
    );
    sent.15
        .set(Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden))));
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.14.borrow().len(), 1);
    assert!(vcx.debug_bounds("create-thread").is_some(), "kept open");
    assert!(vcx.debug_bounds("create-thread-error").is_some());

    sent.15.set(Some(ActionOutcome::Refused(Some(
        WsErrorCode::ThreadExists,
    ))));
    vcx.simulate_keystrokes("enter");
    assert!(vcx.debug_bounds("create-thread").is_none());
    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(
        thread_shown(&shell, &mut vcx),
        Some(ch(50)),
        "the winner opens"
    );
}

/// Developer mode adds Copy Message ID, last in the menu.
#[gpui::test]
fn developer_mode_offers_the_message_id(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(!has(&message_menu(&shell, &mut vcx, 3), "Copy Message ID"));
    DEVELOPER_MODE.set(true);
    let menu = message_menu(&shell, &mut vcx, 3);
    assert_eq!(menu.last().unwrap().label(), "Copy Message ID");
    pick(&mut vcx, &menu, "Copy Message ID");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied, Some(row_id(3).get().to_string()));
}

/// The menu is built when it opens: a row drawn before Developer mode went
/// on offers the entry too.
#[gpui::test]
fn a_row_drawn_before_developer_mode_offers_the_message_id(cx: &mut TestAppContext) {
    let (_, _, mut vcx, _) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = (0..40)
        .rev()
        .find_map(|ix| vcx.debug_bounds(format!("message-row-{ix}").leak()))
        .unwrap();
    DEVELOPER_MODE.set(true);
    vcx.simulate_mouse_down(
        row.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    vcx.simulate_mouse_up(
        row.center(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up enter");
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let ids: Vec<_> = (0..12).map(|n| Some(row_id(n).get().to_string())).collect();
    assert!(ids.contains(&copied), "{copied:?}");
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

/// A "pinned a message" row's menu holds Delete only, which asks first
/// and deletes it; a row the server writes for other things (a group
/// rename) offers no menu at all.
#[gpui::test]
fn a_pin_row_can_be_deleted_from_its_menu(cx: &mut TestAppContext) {
    use owncord_client::types::{ChatMessageKind, GroupEvent, MessageId};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let pin = fixtures::group_row(
        fixtures::GENERAL,
        500,
        2,
        ChatMessageKind::PinAdd,
        GroupEvent::default(),
    );
    append(&models, &mut vcx, 2, Arc::clone(&pin));
    let weak = shell.downgrade();
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &pin, cx));
    let labels: Vec<&str> = menu.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["Delete Message"]);
    pick(&mut vcx, &menu, "Delete Message");
    assert!(sent.7.borrow().is_empty(), "nothing before the confirm");
    click(&mut vcx, "delete-message-confirm");
    assert_eq!(
        *sent.7.borrow(),
        [(
            ch(fixtures::GENERAL),
            MessageId::new(500).unwrap(),
            MessageAction::Delete
        )]
    );

    let rename = fixtures::group_row(
        fixtures::GENERAL,
        501,
        2,
        ChatMessageKind::GroupRename,
        GroupEvent::default(),
    );
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &rename, cx));
    assert!(menu.is_empty(), "no menu on other server rows");
}

fn moderate(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, on: bool) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            c.can_delete_others = Some(on);
            Arc::new(c)
        })
        .collect();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::ChannelTreeChanged { channels }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

/// The thread's menu holds what the viewer may do: nothing for a reader,
/// rename and archive for its starter while it is not locked, lock and
/// delete too for a moderator. Rename keeps a refused name with the reason;
/// delete asks first.
#[gpui::test]
fn the_thread_menu_changes_the_thread_as_far_as_the_viewer_may(cx: &mut TestAppContext) {
    use feat_chat::ThreadPanel;
    use owncord_client::types::{ActionOutcome, ThreadAction, WsErrorCode};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let me = vcx.read_entity(&models, |m, cx| m.servers.read(cx).user(session()));
    moderate(&models, &mut vcx, 2, false);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    let labels = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.update(|_, cx| {
            ThreadPanel::menu(&panel, cx)
                .iter()
                .filter(|i| !i.is_separator())
                .map(|i| i.label().to_owned())
                .collect()
        })
    };
    assert!(labels(&mut vcx).is_empty(), "a reader");
    assert!(vcx.debug_bounds("thread-more").is_none());

    let mut own = map_vote(true);
    own.owner = me;
    thread_delta(&models, &mut vcx, 4, vec![own.clone()]);
    assert_eq!(
        labels(&mut vcx),
        ["Rename thread", "Hide after inactivity", "Archive thread"]
    );
    own.locked = true;
    thread_delta(&models, &mut vcx, 5, vec![own.clone()]);
    assert!(labels(&mut vcx).is_empty(), "locked is the moderators'");
    assert!(vcx.debug_bounds("thread-locked").is_some());

    moderate(&models, &mut vcx, 6, true);
    assert!(vcx.debug_bounds("thread-locked").is_none());
    assert_eq!(
        labels(&mut vcx),
        [
            "Rename thread",
            "Hide after inactivity",
            "Archive thread",
            "Unlock thread",
            "Delete thread"
        ]
    );
    let menu = |vcx: &mut VisualTestContext| vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
    let items = menu(&mut vcx);
    pick(&mut vcx, &items, "Unlock thread");
    assert!(matches!(
        sent.14.borrow().last(),
        Some(ThreadAction::Update {
            locked: Some(false),
            archived: None,
            name: None,
            ..
        })
    ));

    sent.15
        .set(Some(ActionOutcome::Refused(Some(WsErrorCode::Forbidden))));
    pick(&mut vcx, &items, "Rename thread");
    vcx.simulate_input("!");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("rename-thread-error").is_some());
    sent.15.set(None);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("rename-thread").is_none());
    assert!(matches!(
        sent.14.borrow().last(),
        Some(ThreadAction::Update { name: Some(name), .. }) if name == "Map vote!"
    ));

    let before = sent.14.borrow().len();
    pick(&mut vcx, &items, "Delete thread");
    assert_eq!(sent.14.borrow().len(), before, "asks first");
}

/// "Hide after inactivity" in the thread's menu marks the time it has now and sets
/// another; who may not change the thread does not see it (UI-75).
#[gpui::test]
fn the_thread_menu_sets_the_hide_time(cx: &mut TestAppContext) {
    use feat_chat::ThreadPanel;
    use owncord_client::types::ThreadAction;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    moderate(&models, &mut vcx, 2, true);
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let panel = vcx.read_entity(&shell, |s, _| s.thread_panel().clone());
    let times = |vcx: &mut VisualTestContext| {
        let menu = vcx.update(|_, cx| ThreadPanel::menu(&panel, cx));
        let item = menu
            .into_iter()
            .find(|i| i.label() == "Hide after inactivity");
        item.map(|i| i.items().to_vec()).unwrap_or_default()
    };
    let items = times(&mut vcx);
    let labels: Vec<&str> = items.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["1 hour", "24 hours", "3 days", "1 week"]);
    let picked = |items: &[owncord_ui::kit::MenuItem]| -> Vec<bool> {
        items.iter().map(|i| i.is_picked()).collect()
    };
    assert_eq!(picked(&items), [false, true, false, false]);
    pick(&mut vcx, &items, "1 week");
    assert!(matches!(
        sent.14.borrow().last(),
        Some(ThreadAction::Update {
            auto_archive_minutes: Some(10080),
            name: None,
            archived: None,
            locked: None,
            ..
        })
    ));
    let mut week = map_vote(true);
    week.auto_archive_minutes = 10080;
    thread_delta(&models, &mut vcx, 4, vec![week]);
    assert_eq!(picked(&times(&mut vcx)), [false, false, false, true]);
    moderate(&models, &mut vcx, 5, false);
    assert!(times(&mut vcx).is_empty(), "a reader");
}

/// The thread's pin button drops its pinned messages over the thread, which
/// stays open: Escape or a press beside them closes only the list, a jump
/// closes it and goes to the message, Unpin asks for the thread's message.
/// Another thread starts with the list closed (UI-76).
#[gpui::test]
fn a_threads_pins_drop_down_over_it(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*pinned(3)).clone();
    row.channel = ch(50);
    *sent.10.borrow_mut() = vec![Arc::new(row)];
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-pins").is_none());

    click(&mut vcx, "thread-pins-button");
    let (panel, list) = (
        bounds(&mut vcx, "thread-panel"),
        bounds(&mut vcx, "thread-pins"),
    );
    assert!(
        list.left() >= panel.left() && list.right() <= panel.right(),
        "{list:?} in {panel:?}"
    );
    assert_eq!(sent.11.get(), 1, "read once");
    assert!(vcx.debug_bounds("pins-panel").is_none());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-pins").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "pin-unpin-0");
    assert_eq!(
        *sent.7.borrow(),
        [(ch(50), row_id(3), MessageAction::Pin { pinned: false })]
    );
    assert!(
        vcx.debug_bounds("pin-card-0").is_some(),
        "until the server says"
    );
    sent.10.borrow_mut().clear();
    pins_changed(&models, &mut vcx, 50, 3);
    assert!(vcx.debug_bounds("pins-empty").is_some());
    let cover = bounds(&mut vcx, "thread-pins-cover");
    vcx.simulate_click(
        gpui::point(cover.center().x, cover.bottom() - px(8.)),
        gpui::Modifiers::none(),
    );
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("thread-pins").is_none());

    let mut row = (*pinned(4)).clone();
    row.channel = ch(50);
    *sent.10.borrow_mut() = vec![Arc::new(row)];
    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "pin-jump-0");
    assert_eq!(jumps(&sent), [(ch(50), row_id(4))]);
    assert!(vcx.debug_bounds("thread-pins").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "thread-close");
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-pins").is_none(), "closed with it");
}

/// The hand beside the picker's search field sets the skin tone: picks,
/// typed shortcodes and the `:` list use it, emoji without tones stay as
/// they are, and Escape closes the list before the picker (UI-77).
#[gpui::test]
fn the_skin_tone_applies_to_every_way_to_pick(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[]);
    click(&mut vcx, "emoji-button");
    click(&mut vcx, "skin-tone-button");
    assert!(vcx.debug_bounds("skin-tones").is_some());
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("skin-tones").is_none());
    assert!(vcx.debug_bounds("emoji-picker").is_some());

    click(&mut vcx, "skin-tone-button");
    click(&mut vcx, "skin-tone-3");
    assert!(vcx.debug_bounds("skin-tones").is_none());
    vcx.simulate_input("thumbsup");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "\u{1F44D}\u{1F3FD}");

    vcx.simulate_input(" :thumbsup");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input(":eyes: :thumbsup:");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let text = sent.0.borrow().last().map(|s| s.2.clone());
    assert_eq!(
        text.as_deref(),
        Some("\u{1F44D}\u{1F3FD} \u{1F44D}\u{1F3FD} \u{1F440} \u{1F44D}\u{1F3FD}")
    );
}

/// The threads the viewer follows stand under their channel, the newest
/// reply first: five, then "N more" which unfolds the rest. A click opens
/// one beside its channel; its menu marks it as read and unfollows it.
/// Threads not followed or archived have no row (UI-78).
#[gpui::test]
fn followed_threads_stand_under_their_channel(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, ThreadAction, UnreadRow};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut threads: Vec<_> = (0..7_i64)
        .map(|n| {
            let mut t = map_vote(true);
            t.id = ch(50 + n);
            t.name = Arc::from(format!("Thread {n}"));
            t.last_message_at = Some(Arc::from(format!("2026-12-19T1{n}:00:00Z")));
            t
        })
        .collect();
    let (mut other, mut old) = (map_vote(false), map_vote(true));
    (other.id, old.id, old.archived) = (ch(60), ch(61), true);
    threads.extend([other, old]);
    thread_delta(&models, &mut vcx, 2, threads.clone());

    let (newest, fifth) = (
        bounds(&mut vcx, "followed-thread-56"),
        bounds(&mut vcx, "followed-thread-52"),
    );
    let channel = bounds(&mut vcx, "sidebar");
    assert!(newest.top() < fifth.top(), "{newest:?} {fifth:?}");
    assert!(newest.right() <= channel.right());
    for hidden in [
        "followed-thread-51",
        "followed-thread-60",
        "followed-thread-61",
    ] {
        assert!(vcx.debug_bounds(hidden).is_none(), "{hidden}");
    }
    click(&mut vcx, "more-threads-1");
    assert!(vcx.debug_bounds("followed-thread-50").is_some());
    click(&mut vcx, "more-threads-1");
    assert!(vcx.debug_bounds("followed-thread-50").is_none());

    vcx.simulate_keystrokes("alt-down");
    vcx.run_until_parked();
    assert_ne!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    click(&mut vcx, "followed-thread-56");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(56)));

    let mut unread = UnreadRow::default();
    unread.unread = 3;
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let kinds = vec![DeltaKind::UnreadChanged {
                channel: ch(55),
                unread,
            }];
            m.apply_group(DeltaGroup::new(session(), Rev(3), kinds), cx);
        });
    });
    vcx.run_until_parked();
    let menu = vcx.read_entity(&shell, |s, cx| s.followed_menu(ch(55), cx));
    let labels: Vec<&str> = menu.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["Mark as Read", "Unfollow Thread"]);
    pick(&mut vcx, &menu, "Mark as Read");
    assert_eq!(sent.22.borrow().last(), Some(&vec![ch(55)]));
    pick(&mut vcx, &menu, "Unfollow Thread");
    assert!(matches!(
        sent.14.borrow().last(),
        Some(ThreadAction::Follow { thread, follow: false }) if *thread == ch(55)
    ));
    let read = vcx.read_entity(&shell, |s, cx| s.followed_menu(ch(56), cx));
    assert!(!read[0].is_enabled(), "nothing to read");
    for t in &mut threads {
        t.following = Some(false);
    }
    thread_delta(&models, &mut vcx, 4, threads);
    assert!(vcx.debug_bounds("followed-thread-56").is_none());
}

/// An archived thread says that sending reopens it; a starter that was
/// deleted says so in its place.
#[gpui::test]
fn the_thread_panel_says_archived_and_deleted_starter(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-archived-note").is_none());
    assert!(vcx.debug_bounds("thread-starter-deleted").is_none());
    let mut old = map_vote(true);
    (old.archived, old.starter) = (true, None);
    thread_delta(&models, &mut vcx, 3, vec![old]);
    assert!(vcx.debug_bounds("thread-archived-note").is_some());
    assert!(vcx.debug_bounds("thread-starter-deleted").is_some());
    assert!(vcx.debug_bounds("thread-starter").is_none());
}

/// Reply, the lists and edit in place work in the thread's own message box.
/// Closing the thread drops them and keeps picked mentions with its draft;
/// a thread closed to the viewer offers none of it.
#[gpui::test]
fn the_thread_replies_completes_and_edits_in_place(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev};
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let me = vcx.read_entity(&models, |m, cx| m.servers.read(cx).user(session()));
    let row = |own: bool, n: i64| {
        let rows = fixtures::messages(50, 12);
        let row = rows.iter().find(|r| (Some(r.author) == me) == own).unwrap();
        let mut row = (**row).clone();
        row.key = MessageKey::Server(owncord_client::types::MessageId::new(n).unwrap());
        Arc::new(row)
    };
    let (theirs, mine) = (row(false, 901), row(true, 902));
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(3),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(50)),
                        rows: vec![Arc::clone(&theirs), Arc::clone(&mine)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let gates = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            let (a, b) = (s.affordances_for(&theirs, cx), s.affordances_for(&mine, cx));
            (a.reply, a.react, b.edit)
        })
    };
    assert_eq!(gates(&mut vcx), (true, true, true));

    let panel = bounds(&mut vcx, "thread-panel");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&theirs, window, cx)));
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    for part in ["reply-bar", "autocomplete-0"] {
        let b = bounds(&mut vcx, part);
        assert!(panel.contains(&b.center()), "{part}: {b:?} in {panel:?}");
    }
    vcx.simulate_keystrokes("tab");
    vcx.simulate_input("you");
    // Another pane's Escape order: the reply goes, then the thread.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("reply-bar").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(thread_shown(&shell, &mut vcx), None);

    click(&mut vcx, "thread-chip-3");
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&theirs, window, cx)));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.9.borrow().last().cloned().unwrap();
    assert_eq!(last.1, "hey <@2> you", "the pick came back with the draft");
    assert_eq!(Some(last.2.id), theirs.server_id());

    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let field = bounds(&mut vcx, "edit-field");
    assert!(panel.contains(&field.center()), "{field:?} in {panel:?}");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("edit-field").is_none());
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));

    moderate(&models, &mut vcx, 4, false);
    let mut locked = map_vote(true);
    locked.locked = true;
    thread_delta(&models, &mut vcx, 5, vec![locked]);
    assert_eq!(gates(&mut vcx), (false, false, false), "locked");
}

/// A message in a thread follows the parent channel's verdicts: Pin and
/// Delete of another's message as the parent allows them, never the rules
/// of a DM. Edit goes where the viewer may not post.
#[gpui::test]
fn thread_messages_follow_the_parent_channels_rules(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    let theirs = |vcx: &mut VisualTestContext, channel: i64| {
        let me = vcx.update(|_, cx| models.read(cx).servers.read(cx).user(session()));
        let rows = fixtures::messages(channel, 12);
        let row = rows.iter().find(|r| Some(r.author) != me).unwrap();
        vcx.read_entity(&shell, |s, cx| s.affordances_for(row, cx))
    };
    let set = |vcx: &mut VisualTestContext, rev: u64, pin: bool, delete: bool| {
        let channels = fixtures::channels()
            .iter()
            .map(|c| {
                let mut c = (**c).clone();
                (c.can_pin, c.can_delete_others) = (Some(pin), Some(delete));
                c.can_send = Some(false);
                Arc::new(c)
            })
            .collect();
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::ChannelTreeChanged { channels }],
                    ),
                    cx,
                );
            });
        });
        vcx.run_until_parked();
    };
    set(&mut vcx, 3, false, true);
    let moderator = theirs(&mut vcx, 50);
    assert!(moderator.delete && !moderator.pin);
    set(&mut vcx, 4, false, false);
    let member = theirs(&mut vcx, 50);
    assert!(!member.delete && !member.pin && !member.create_thread);
    // A thread this client does not know offers no moderation either.
    let unknown = theirs(&mut vcx, 51);
    assert!(!unknown.delete && !unknown.pin);

    let own = vcx.update(|_, cx| {
        let me = models.read(cx).servers.read(cx).user(session());
        let rows = fixtures::messages(fixtures::GENERAL, 12);
        rows.iter().find(|r| Some(r.author) == me).cloned().unwrap()
    });
    let own = vcx.read_entity(&shell, |s, cx| s.affordances_for(&own, cx));
    assert!(!own.edit && own.delete, "no edit where posting is refused");
}

/// A server whose emoji 3 has a picture and whose emoji 4 does not arrive.
struct EmojiServer;

impl owncord_client::images::MediaFetch for EmojiServer {
    fn fetch(
        &self,
        _: SessionId,
        path: String,
        _: u64,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::MediaReply, owncord_client::images::TransportError>,
    > {
        // A 1 x 1 GIF.
        const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        Box::pin(async move {
            if path == "/api/v1/emoji/3/image" {
                Ok(owncord_client::images::MediaReply {
                    bytes: GIF.to_vec(),
                    content_type: None,
                })
            } else {
                Err(owncord_client::images::TransportError::Closed)
            }
        })
    }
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

/// `:shortcode:` in a message and in a reaction draws the server emoji's
/// picture; one whose picture does not arrive, and every one once the
/// server removes it, reads as its text again.
#[gpui::test]
fn server_emoji_draw_in_messages_and_reactions_until_removed(cx: &mut TestAppContext) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::Reaction;

    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        feat_chat::init_pictures(Arc::new(EmojiServer), cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages_with(fixtures::GENERAL, &["x"; 13])[12]).clone();
    row.reactions = Arc::from(vec![Reaction {
        emoji: Arc::from(":wave:"),
        count: 2,
        me: false,
    }]);
    let texts = ["x"; 13].map(|_| "both :WAVE: and :lost: and :nosuch:");
    let with_text = fixtures::messages_with(fixtures::GENERAL, &texts);
    row.content = with_text[12].content.clone();
    row.rich = Arc::clone(&with_text[12].rich);
    append(&models, &mut vcx, 2, Arc::new(row));
    assert!(vcx.debug_bounds("emoji-layer").is_none(), "no emoji yet");
    assert!(vcx.debug_bounds("emoji-picture").is_none());

    set_emoji(&models, &mut vcx, 3, &[(3, "wave"), (4, "lost")]);
    assert!(drawn_soon(&mut vcx, "emoji-layer"), "in the message");
    assert!(drawn_soon(&mut vcx, "emoji-picture"), "in the reaction");

    set_emoji(&models, &mut vcx, 4, &[(4, "lost")]);
    assert!(vcx.debug_bounds("emoji-layer").is_none(), "text again");
    assert!(vcx.debug_bounds("emoji-picture").is_none());
    vcx.update(|_, cx| Tokio::shutdown(cx, std::time::Duration::from_secs(1)));
}

/// A message of nothing but emoji is large, the server's emoji included
/// while they have a picture; words, or more than 27, are not. An edited
/// one keeps "(edited)" small, on a line of its own.
#[gpui::test]
fn a_message_of_only_emoji_is_large(cx: &mut TestAppContext) {
    use owncord_bridge::{RuntimeSlot, Tokio};

    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        feat_chat::init_pictures(Arc::new(EmojiServer), cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(3, "wave"), (4, "lost")]);
    let mut rev = 2;
    let mut send = |vcx: &mut VisualTestContext, text: &str, edited: bool| {
        rev += 1;
        let mut row = (*fixtures::messages_with(fixtures::GENERAL, &["x"; 13])[12]).clone();
        row.key = owncord_client::types::MessageKey::Server(MessageId::new(900 + rev).unwrap());
        row.content = Arc::from(text);
        row.rich = owncord_client::types::rich_of(text);
        row.edited_at = edited.then(|| Arc::from("2026-12-22T10:00:00Z"));
        append(&models, vcx, u64::try_from(rev).unwrap(), Arc::new(row));
        vcx.run_until_parked();
    };
    let many = "\u{1F602}".repeat(28);
    for text in ["\u{1F602} ok", &many, ":nosuch:"] {
        send(&mut vcx, text, false);
        assert!(vcx.debug_bounds("jumbo").is_none(), "{text}");
    }
    send(&mut vcx, "\u{1F602} :wave:", false);
    let plain = bounds(&mut vcx, "jumbo").size.height;
    assert!(plain > px(48.), "{plain:?}");
    assert!(drawn_soon(&mut vcx, "emoji-layer"));
    send(&mut vcx, "\u{1F602}", true);
    let edited = bounds(&mut vcx, "jumbo").size.height;
    assert_eq!(edited, plain, "the mark is not in the large line");
    vcx.update(|_, cx| Tokio::shutdown(cx, std::time::Duration::from_secs(1)));
}

/// The picker lists the server's emoji under "Server" and finds them by
/// shortcode; a pick reacts with `:shortcode:` and leads the quick
/// reactions, but only while the server has that emoji.
#[gpui::test]
fn the_picker_offers_server_emoji_and_forgets_removed_ones(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(3, "blob"), (4, "wave")]);
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(vcx.read_entity(&picker, |p, _| p.headings())[0], "server");
    let shown = vcx.read_entity(&picker, |p, _| p.shown());
    assert_eq!((&*shown[0], &*shown[1]), (":blob:", ":wave:"));
    vcx.simulate_input("wav");
    vcx.run_until_parked();
    assert_eq!(&*vcx.read_entity(&picker, |p, _| p.shown())[0], ":wave:");
    click(&mut vcx, "emoji-0");
    assert_eq!(
        *sent.7.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react(":wave:", Add))]
    );
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(sent.7.borrow()[1].2, react(":wave:", Add));

    set_emoji(&models, &mut vcx, 3, &[(3, "blob")]);
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(sent.7.borrow()[2].2, react("\u{1F44D}", Add), "the default");
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings())[0],
        "server",
        "no Recent row for an emoji the server dropped"
    );
}

/// `:` lists the server's emoji before the Unicode ones; a pick puts its
/// shortcode in.
#[gpui::test]
fn the_colon_list_puts_server_emoji_first(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(4, "wavey")]);
    vcx.simulate_input(":wave");
    vcx.run_until_parked();
    let list = rows(&shell, &mut vcx).unwrap();
    assert_eq!(list[0], ":wavey:");
    assert!(list.len() > 1, "then the Unicode ones");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), ":wavey: ");
}

fn msg(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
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

/// The sample's three hits: two in `general` (one between them in `games`,
/// which the panel groups after the first `general` hit).
fn three_hits() -> SearchPage {
    fixtures::search_page(
        vec![
            hit(100, 1, "general", 1, "The lobby link for tonight"),
            hit(101, 2, "games", 2, "Who keeps closing the lobby?"),
            hit(102, 1, "general", 3, "Lobby opens at 20:00"),
        ],
        None,
    )
}

fn script(sent: &Rc<Sent>, wait_ms: u64, reply: Result<SearchPage, SearchFailure>) {
    sent.18
        .borrow_mut()
        .push_back((Duration::from_millis(wait_ms), reply));
}

fn searches(sent: &Rc<Sent>) -> Vec<SearchRequest> {
    sent.17.borrow().iter().map(|(_, r)| r.clone()).collect()
}

fn hit_ids(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<i64> {
    vcx.read_entity(shell, |s, _| {
        s.search_hit_ids().into_iter().map(MessageId::get).collect()
    })
}

/// Ctrl+F, the words, Enter.
fn search_for(vcx: &mut VisualTestContext, words: &str) {
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input(words);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
}

/// The right side holds one panel: a search replaces the pins, and pins
/// opened over the results replace the search.
#[gpui::test]
fn the_results_and_the_pins_take_turns(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-panel");
    assert!(vcx.debug_bounds("pins-panel").is_none());

    click(&mut vcx, "toggle-pins");
    bounds(&mut vcx, "pins-panel");
    assert!(vcx.debug_bounds("search-panel").is_none());
    assert!(!vcx.read_entity(&shell, |s, _| s.search_panel_open()));

    vcx.simulate_keystrokes("escape");
    assert!(
        vcx.debug_bounds("member-list").is_some(),
        "members are back"
    );
}

/// The member toggle over the results shows the member list at once: as an
/// overlay in a medium window, and docked even when it was hidden before.
#[gpui::test]
fn the_member_toggle_replaces_the_results(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-overlay");
    click(&mut vcx, "toggle-members");
    assert!(vcx.debug_bounds("search-overlay").is_none());
    bounds(&mut vcx, "member-overlay");

    vcx.simulate_resize(size(px(1280.), px(720.)));
    vcx.run_until_parked();
    if vcx.debug_bounds("member-list").is_some() {
        click(&mut vcx, "toggle-members");
    }
    assert!(vcx.debug_bounds("member-list").is_none(), "hidden first");
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "toggle-members");
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");
}

/// Ctrl+K over open results jumps; a click into the field keeps it so.
#[gpui::test]
fn a_click_keeps_the_jump_search_over_open_results(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("gen");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
    click(&mut vcx, "search");
    bounds(&mut vcx, "jump-results");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "gen");
}

fn filter_rows(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Vec<String> {
    vcx.read_entity(shell, |s, _| s.filter_rows())
        .unwrap_or_default()
}

fn field(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.search_text(cx))
        .to_string()
}

/// An input method that starts composing while the list shows keeps its keys:
/// Tab and the arrows do not reach the list.
#[gpui::test]
fn the_filter_list_leaves_a_composition_alone(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("in:gen");
    vcx.run_until_parked();
    bounds(&mut vcx, "filter-list");
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.search_field().simulate_preedit("か", 1, window, cx);
        });
    });
    vcx.simulate_keystrokes("down");
    vcx.run_until_parked();
    let pick = vcx.read_entity(&shell, |s, _| s.filter_pick());
    assert_eq!(pick, Some(0), "the pick did not move");
    vcx.simulate_keystrokes("tab");
    assert_eq!(field(&shell, &mut vcx), "in:genか", "nothing completed");
}

/// UI-33: the list under the field offers what fits the filter being typed;
/// Tab completes it, Enter searches and closes the list.
#[gpui::test]
fn the_filter_list_completes_what_is_typed(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.run_until_parked();
    bounds(&mut vcx, "filter-list");
    assert_eq!(filter_rows(&shell, &mut vcx).len(), 8, "the filter words");

    vcx.simulate_input("lobby in:gen");
    vcx.run_until_parked();
    assert_eq!(filter_rows(&shell, &mut vcx)[0], "lobby in:general ");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "lobby in:general ");
    assert!(searches(&sent).is_empty(), "Tab does not search");

    // Down and Up move the pick, around the ends too.
    vcx.simulate_keystrokes("down down up up up tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "lobby in:general pinned:");
    vcx.simulate_keystrokes("tab enter");
    vcx.run_until_parked();
    assert_eq!(searches(&sent)[0].query, "lobby in:general pinned:true");
    assert!(vcx.debug_bounds("filter-list").is_none());
    assert_eq!(hit_ids(&shell, &mut vcx).len(), 3);

    // The keys belong to the results now.
    vcx.simulate_keystrokes("down");
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(1));
}

/// A click completes a row at the caret and keeps the words after it; a
/// caret that moved since the list was drawn types nothing.
#[gpui::test]
fn a_clicked_filter_row_lands_at_the_caret(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("has:");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    let row = bounds(&mut vcx, "filter-row-1");
    assert!(row.left() >= list.left() && row.right() <= list.right());
    click(&mut vcx, "filter-row-1");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "has:image ");

    vcx.simulate_input("fr");
    vcx.simulate_keystrokes("left");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "has:image fr", "the caret moved");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(field(&shell, &mut vcx), "has:image from:r");

    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none());
}

/// The jump search has no filter list, and a small window still shows the
/// whole of it.
#[gpui::test]
fn the_filter_list_fits_a_small_window(cx: &mut TestAppContext) {
    let (_shell, _sent, mut vcx) = open(cx, size(px(640.), px(480.)));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("from:");
    vcx.run_until_parked();
    let list = bounds(&mut vcx, "filter-list");
    assert!(
        list.left() >= px(0.) && list.right() <= px(640.) && list.bottom() <= px(480.),
        "{list:?}"
    );
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("from:");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("filter-list").is_none());
}

/// A click into the field keeps the words of a message search, while they
/// are typed and while their results are open.
#[gpui::test]
fn a_click_into_a_message_search_keeps_its_words(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby");
    click(&mut vcx, "search");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "lobby");
    vcx.simulate_keystrokes("enter escape");
    vcx.run_until_parked();
    click(&mut vcx, "search");
    assert_eq!(vcx.read_entity(&shell, |s, cx| s.search_text(cx)), "lobby");
    assert!(vcx.debug_bounds("jump-results").is_none());
}

/// UI-09 and UI-32: Ctrl+F searches messages instead of jumping, and the
/// results open in the right panel (380 px, in place of the member list),
/// grouped by channel, with a chip for the filter and the count.
#[gpui::test]
fn ctrl_f_searches_messages_into_a_grouped_panel(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    vcx.simulate_keystrokes("ctrl-f");
    vcx.simulate_input("lobby from:fox");
    vcx.run_until_parked();
    assert!(
        vcx.debug_bounds("jump-results").is_none(),
        "message search lists no jump targets"
    );
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();

    let asked = searches(&sent);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].query, "lobby from:fox");
    assert_eq!(asked[0].sort, SearchSort::Recent, "newest is the default");
    assert_eq!(asked[0].channel, None, "the whole server is the default");
    assert_eq!(sent.17.borrow()[0].0, session());

    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);
    assert_eq!(bounds(&mut vcx, "search-panel").size.width, px(380.));
    assert!(
        vcx.debug_bounds("member-list").is_none(),
        "it takes the list's place"
    );
    bounds(&mut vcx, "search-group-0");
    bounds(&mut vcx, "search-group-1");
    assert!(vcx.debug_bounds("search-group-2").is_none());
    for name in ["search-hit-0", "search-hit-1", "search-hit-2"] {
        bounds(&mut vcx, name);
    }
    bounds(&mut vcx, "search-chip-0");
    bounds(&mut vcx, "search-count");
    bounds(&mut vcx, "search-hit-selected");

    // Escape leaves the field; the panel stays until its X.
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    bounds(&mut vcx, "search-panel");
    click(&mut vcx, "search-close");
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");

    // Ctrl+K still jumps.
    vcx.simulate_keystrokes("ctrl-k");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
}

/// A click and Enter open a hit: its channel opens and the window is asked
/// to jump to the message.
#[gpui::test]
fn a_hit_opens_its_channel_and_jumps(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);

    // Click: the `games` hit is third in the list.
    click(&mut vcx, "search-hit-2");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    assert_eq!(
        sent.19.borrow().as_slice(),
        [(session(), WindowKey(ch(2)), msg(101))]
    );

    // Keys: Ctrl+F brings the words back, Up and Down pick, Enter opens.
    vcx.simulate_keystrokes("ctrl-f up up enter");
    vcx.run_until_parked();
    assert_eq!(vcx.read_entity(&shell, |s, _| s.search_pick()), Some(0));
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(1)));
    assert_eq!(
        sent.19.borrow().last().map(|j| (j.1, j.2)),
        Some((WindowKey(ch(1)), msg(100)))
    );

    assert_eq!(
        searches(&sent).len(),
        1,
        "Enter on the same words does not search again"
    );
}

/// A hit in a thread opens the thread beside its parent channel, in the
/// results' place, at the message.
#[gpui::test]
fn a_thread_hit_opens_the_thread_and_jumps(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    script(&sent, 0, Ok(thread_hit()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(fixtures::GENERAL)));
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert!(vcx.debug_bounds("search-panel").is_none());
    assert_eq!(
        sent.19.borrow().as_slice(),
        [(session(), WindowKey(ch(50)), msg(103))]
    );
    assert!(sent.30.borrow().is_empty(), "a known thread is not read");
}

/// A thread the client does not know is read first. One that is gone says
/// so and the results stay; one that arrives after the viewer went to
/// another channel does not open.
#[gpui::test]
fn a_hit_in_an_unknown_thread_reads_it_first(cx: &mut TestAppContext) {
    use owncord_client::types::JumpLanding;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(thread_hit()));
    search_for(&mut vcx, "lobby");

    sent.31.set(Some(JumpLanding::Gone));
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    assert_eq!(sent.30.borrow().as_slice(), [ch(50)]);
    bounds(&mut vcx, "search-panel");
    thread_delta(&models, &mut vcx, 2, vec![]);
    assert_eq!(thread_shown(&shell, &mut vcx), None);

    // Read, but the viewer leaves before it arrives.
    sent.31.set(Some(JumpLanding::Found));
    click(&mut vcx, "search-hit-0");
    vcx.update(|_, cx| shell.update(cx, |s, cx| s.select_channel(ch(3), cx)));
    vcx.run_until_parked();
    thread_delta(&models, &mut vcx, 3, vec![map_vote(false)]);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(sent.19.borrow().is_empty());

    // Read, and it arrives.
    thread_delta(&models, &mut vcx, 4, vec![]);
    click(&mut vcx, "search-hit-0");
    vcx.run_until_parked();
    thread_delta(&models, &mut vcx, 5, vec![map_vote(false)]);
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    assert_eq!(
        sent.19.borrow().as_slice(),
        [(session(), WindowKey(ch(50)), msg(103))]
    );
}

fn thread_hit() -> SearchPage {
    let mut hit = hit(103, 50, "Map vote", 4, "lobby rules");
    hit.thread_parent_id = Some(ch(fixtures::GENERAL));
    fixtures::search_page(vec![hit], None)
}

/// Changing the sort or the scope asks again with the right request; a
/// reply to the search it replaced never shows.
#[gpui::test]
fn sort_and_scope_rerun_and_a_stale_reply_is_dropped(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    // The first search is slow; the second answers at once.
    script(
        &sent,
        100,
        Ok(fixtures::search_page(
            vec![hit(1, 1, "general", 1, "old lobby")],
            None,
        )),
    );
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(2, 1, "general", 1, "new lobby")],
            None,
        )),
    );
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(3, 1, "general", 1, "scoped lobby")],
            None,
        )),
    );
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-spinner");
    bounds(&mut vcx, "search-skeleton-0");
    assert_eq!(hit_ids(&shell, &mut vcx), Vec::<i64>::new());

    click(&mut vcx, "search-sort-best");
    assert_eq!(hit_ids(&shell, &mut vcx), [2]);
    vcx.executor().advance_clock(Duration::from_millis(200));
    vcx.run_until_parked();
    assert_eq!(
        hit_ids(&shell, &mut vcx),
        [2],
        "the slow reply came too late"
    );

    click(&mut vcx, "search-scope-channel");
    assert_eq!(hit_ids(&shell, &mut vcx), [3]);
    let asked = searches(&sent);
    assert_eq!(asked.len(), 3);
    assert_eq!(
        (asked[0].sort, asked[0].channel),
        (SearchSort::Recent, None)
    );
    assert_eq!(
        (asked[1].sort, asked[1].channel),
        (SearchSort::Relevance, None)
    );
    assert_eq!(
        (asked[2].sort, asked[2].channel),
        (SearchSort::Relevance, Some(ch(1)))
    );
    assert!(asked.iter().all(|r| r.query == "lobby"));
}

/// 32S: a failure shows its state; the first has Retry, which asks again.
#[gpui::test]
fn a_failed_search_offers_retry(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Err(SearchFailure::Network));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-failed");
    assert_eq!(hit_ids(&shell, &mut vcx), Vec::<i64>::new());
    click(&mut vcx, "search-retry");
    assert!(vcx.debug_bounds("search-failed").is_none());
    assert_eq!(hit_ids(&shell, &mut vcx), [100, 102, 101]);
    assert_eq!(searches(&sent).len(), 2);
    assert_eq!(searches(&sent)[0], searches(&sent)[1], "the same search");
}

/// A hit written by a webhook or brought over from elsewhere carries the
/// label its message has; a member's carries none.
#[gpui::test]
fn a_hit_without_a_member_author_is_labelled(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let mut page = three_hits();
    page.results[0].webhook_author = Some(owncord_client::types::WebhookAuthor {
        webhook_id: None,
        name: "CI".into(),
        avatar_id: None,
    });
    page.results[1].imported_author = Some(owncord_client::types::ImportedAuthor {
        name: "Ann".into(),
        color: None,
    });
    script(&sent, 0, Ok(page));
    search_for(&mut vcx, "lobby");
    let tags = ["search-hit-tag-0", "search-hit-tag-1", "search-hit-tag-2"]
        .map(|s| vcx.debug_bounds(s).is_some());
    assert_eq!(tags.iter().filter(|t| **t).count(), 2);
}

/// The words of a hit from a blocked user are replaced, and come back when
/// the user is unblocked while the results are open.
#[gpui::test]
fn a_hit_from_a_blocked_user_hides_its_words(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    let hidden = |vcx: &mut VisualTestContext| {
        [
            "search-hit-blocked-0",
            "search-hit-blocked-1",
            "search-hit-blocked-2",
        ]
        .map(|s| vcx.debug_bounds(s).is_some())
    };
    assert_eq!(hidden(&mut vcx), [false; 3]);
    vcx.update(|_, cx| {
        fixtures::set_blocks(
            &models,
            session(),
            vec![owncord_client::types::UserId::new(3).unwrap()],
            cx,
        );
    });
    vcx.run_until_parked();
    assert_eq!(hidden(&mut vcx).iter().filter(|h| **h).count(), 1);
    vcx.update(|_, cx| fixtures::set_blocks(&models, session(), vec![], cx));
    vcx.run_until_parked();
    assert_eq!(hidden(&mut vcx), [false; 3]);
}

/// 32S: no results, too many searches, an unfinished filter, too broad.
#[gpui::test]
fn the_other_states_read_as_designed(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(fixtures::search_page(Vec::new(), None)));
    script(&sent, 0, Err(SearchFailure::RateLimited));
    script(&sent, 0, Err(SearchFailure::BadQuery));
    let many = (1..=i64::from(SEARCH_PAGE))
        .map(|n| hit(n, 1, "general", 1, "lobby"))
        .collect();
    script(&sent, 0, Ok(fixtures::search_page(many, None)));

    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-none");
    click(&mut vcx, "search-sort-best");
    bounds(&mut vcx, "search-rate-limited");
    assert!(vcx.debug_bounds("search-retry").is_none());
    click(&mut vcx, "search-sort-newest");
    bounds(&mut vcx, "search-bad-filter");
    click(&mut vcx, "search-sort-best");
    bounds(&mut vcx, "search-too-broad");
    assert!(vcx.debug_bounds("search-load-more").is_none());
}

/// Edge case: a page that fails after the first keeps the hits and offers
/// Retry under them; Load more asks newest first, before the cursor.
#[gpui::test]
fn more_pages_load_and_a_failed_page_retries(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(9, 1, "general", 1, "lobby")],
            Some(9),
        )),
    );
    script(&sent, 0, Err(SearchFailure::Network));
    script(
        &sent,
        0,
        Ok(fixtures::search_page(
            vec![hit(8, 1, "general", 2, "lobby")],
            None,
        )),
    );
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-load-more");
    click(&mut vcx, "search-load-more");
    bounds(&mut vcx, "search-more-failed");
    assert_eq!(hit_ids(&shell, &mut vcx), [9], "the first page stays");
    click(&mut vcx, "search-more-retry");
    assert_eq!(hit_ids(&shell, &mut vcx), [9, 8]);
    assert!(vcx.debug_bounds("search-load-more").is_none());
    let asked = searches(&sent);
    assert_eq!(asked.len(), 3);
    assert_eq!(asked[1], asked[2]);
    assert_eq!(
        (asked[1].sort, asked[1].before),
        (SearchSort::Recent, Some(msg(9)))
    );
}

/// Removing a filter chip takes it out of the field and searches again.
#[gpui::test]
fn removing_a_chip_edits_the_query_and_searches_again(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby from:fox has:link");
    bounds(&mut vcx, "search-chip-1");
    click(&mut vcx, "search-chip-remove-0");
    let field = vcx.read_entity(&shell, |s, cx| s.search_text(cx));
    assert_eq!(field, "lobby has:link");
    assert_eq!(searches(&sent)[1].query, "lobby has:link");
    assert!(vcx.debug_bounds("search-chip-1").is_none());
}

/// Below 1280 px the panel opens over the chat, as the member list does.
#[gpui::test]
fn the_panel_is_an_overlay_in_a_medium_window(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    bounds(&mut vcx, "search-overlay");
    bounds(&mut vcx, "search-hit-0");
}

/// Closing the results (X) leaves message-search mode: the field jumps again.
#[gpui::test]
fn the_field_jumps_again_after_the_panel_closes(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    click(&mut vcx, "search-close");
    click(&mut vcx, "search");
    vcx.simulate_input("m");
    vcx.run_until_parked();
    bounds(&mut vcx, "jump-results");
}

/// Escape closes the panel when the focus is in it; in the field it only
/// leaves the field. Below 1280 px (an overlay) Escape anywhere closes it.
#[gpui::test]
fn escape_closes_the_panel_from_inside_it(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("escape");
    bounds(&mut vcx, "search-panel");
    // A press on the panel's own surface gives it the focus.
    let count = bounds(&mut vcx, "search-count");
    vcx.simulate_click(count.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-panel").is_none());
    bounds(&mut vcx, "member-list");
}

#[gpui::test]
fn escape_closes_the_overlay_panel_anywhere(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1000.), px(720.)));
    script(&sent, 0, Ok(three_hits()));
    search_for(&mut vcx, "lobby");
    vcx.simulate_keystrokes("escape");
    bounds(&mut vcx, "search-overlay");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("search-overlay").is_none());
}

/// A 1 x 1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Waits, in real time, until `name` is drawn `width` wide.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn width_soon(vcx: &mut VisualTestContext, name: &'static str, width: Pixels) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if vcx
            .debug_bounds(name)
            .is_some_and(|b| b.size.width == width)
        {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// A 1 x 1 GIF of two frames that show for a second each.
fn moving_gif() -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend([1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    for code in [0x44, 0x4c] {
        b.extend([0x21, 0xf9, 4, 0, 100, 0, 0, 0]);
        b.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0]);
    }
    b.push(0x3b);
    b
}

/// A server that serves every picture as [`PNG`], failing each fetch from
/// the `fail_from`-th on (0: never), and sites that serve a 64 x 48 one.
#[derive(Default)]
struct Pics {
    fetches: std::sync::atomic::AtomicUsize,
    fail_from: std::sync::atomic::AtomicUsize,
    /// The paths asked for, in order.
    paths: std::sync::Mutex<Vec<String>>,
    /// Serve [`moving_gif`] in place of [`PNG`].
    gif: std::sync::atomic::AtomicBool,
    /// Serve a large photo in place of [`PNG`].
    big: std::sync::atomic::AtomicBool,
    /// Stickers answer 404.
    no_stickers: std::sync::atomic::AtomicBool,
}

impl Pics {
    fn fetched(&self) -> usize {
        self.fetches.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl owncord_client::images::MediaFetch for Pics {
    fn fetch(
        &self,
        _: SessionId,
        path: String,
        _: u64,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::MediaReply, owncord_client::images::TransportError>,
    > {
        use std::sync::atomic::Ordering;
        let n = self.fetches.fetch_add(1, Ordering::SeqCst) + 1;
        let from = self.fail_from.load(Ordering::SeqCst);
        let fail = from != 0 && n >= from;
        self.paths.lock().unwrap().push(path.clone());
        let bytes = if self.big.load(Ordering::SeqCst) {
            owncord_client::images::encode_png(2500, 1800, &vec![128; 2500 * 1800 * 4]).unwrap()
        } else if self.gif.load(Ordering::SeqCst) {
            moving_gif()
        } else {
            PNG.to_vec()
        };
        let gone = path.starts_with("/api/v1/stickers/") && self.no_stickers.load(Ordering::SeqCst);
        Box::pin(async move {
            if gone {
                return Err(owncord_client::images::TransportError::Http {
                    status: 404,
                    api_code: None,
                });
            }
            if fail {
                return Err(owncord_client::images::TransportError::Closed);
            }
            Ok(owncord_client::images::MediaReply {
                bytes,
                content_type: None,
            })
        })
    }

    fn external(
        &self,
        _: SessionId,
        _: Arc<str>,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<Arc<Vec<u8>>, owncord_client::images::ExternalFailure>,
    > {
        let png = owncord_client::images::encode_png(64, 48, &[128; 64 * 48 * 4]).unwrap();
        Box::pin(async move { Ok(Arc::new(png)) })
    }
}

fn picture(id: &str) -> owncord_client::types::Attachment {
    owncord_client::types::Attachment {
        id: id.into(),
        filename: format!("{id}.png"),
        size: 2_400_000,
        mime_type: Some("image/png".into()),
        url: None,
        width: Some(4032),
        height: Some(3024),
    }
}

/// Opens the shell with the [`Pics`] fake behind the image store and row
/// 12 holding `text` and the pictures `ids`; content from other sites
/// loads automatically on the server.
fn with_pictures(
    cx: &mut TestAppContext,
    text: &str,
    ids: &[&str],
    fail_from: usize,
) -> (
    Entity<ServerShell>,
    VisualTestContext,
    Entity<ViewModels>,
    Arc<Pics>,
    Arc<owncord_client::types::MessageRow>,
) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let pics = Arc::new(Pics::default());
    pics.fail_from
        .store(fail_from, std::sync::atomic::Ordering::SeqCst);
    // A picture named "gif…" makes the server serve one.
    let gif = ids.iter().any(|id| id.starts_with("gif"));
    pics.gif.store(gif, std::sync::atomic::Ordering::SeqCst);
    let big = ids.iter().any(|id| id.starts_with("big"));
    pics.big.store(big, std::sync::atomic::Ordering::SeqCst);
    let fetch = Arc::clone(&pics) as Arc<dyn owncord_client::images::MediaFetch>;
    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        feat_chat::init_pictures(fetch, cx);
    });
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    profiles
        .set_external_content(
            "chat.example:8443",
            Some(owncord_client::ExternalChoice::Auto),
        )
        .unwrap();
    vcx.update(|_, cx| feat_chat::init_external_content(profiles, cx));
    let mut texts = vec!["hello"; 12];
    texts.push(text);
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    row.attachments = Arc::from(ids.iter().map(|id| picture(id)).collect::<Vec<_>>());
    let row = Arc::new(row);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::clone(&row)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (shell, vcx, models, pics, row)
}

fn viewer(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<(usize, usize)> {
    vcx.update(|_, cx| shell.read(cx).viewer_position(cx))
}

fn composer_focused(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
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

/// A click on a picture opens the viewer over the window on that picture
/// (UI-22); the arrow keys, the arrows and the thumbnails step through the
/// message's pictures, wrapping round; +/- and the buttons zoom; Escape
/// closes it and gives the focus back.
#[gpui::test]
fn a_picture_opens_the_viewer_which_steps_and_closes_on_escape(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1", "p2"], 0);
    assert!(composer_focused(&shell, &mut vcx));
    assert_eq!(viewer(&shell, &mut vcx), None);

    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    let full = bounds(&mut vcx, "image-viewer");
    assert_eq!((full.size.width, full.size.height), (px(1280.), px(720.)));
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    assert!(drawn_soon(&mut vcx, "image-viewer-thumb-2"));
    let focused = vcx.update(|w, cx| shell.read(cx).viewer_focused(w, cx));
    assert_eq!(focused, Some(true));
    assert!(vcx.debug_bounds("image-viewer-save").is_some());
    assert!(
        vcx.debug_bounds("image-viewer-open").is_none(),
        "an attachment has no public address to open"
    );

    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 3)), "wraps round");
    vcx.simulate_keystrokes("left");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    click(&mut vcx, "image-viewer-prev");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    click(&mut vcx, "image-viewer-next");
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    click(&mut vcx, "image-viewer-thumb-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 3)));

    let zoom = |vcx: &mut VisualTestContext| vcx.update(|_, cx| shell.read(cx).viewer_zoom(cx));
    vcx.simulate_keystrokes("=");
    assert_eq!(zoom(&mut vcx), Some(130));
    vcx.simulate_keystrokes("-");
    assert_eq!(zoom(&mut vcx), Some(100));
    click(&mut vcx, "image-viewer-zoom-in");
    assert_eq!(zoom(&mut vcx), Some(130));
    click(&mut vcx, "image-viewer-fit");
    assert_eq!(zoom(&mut vcx), Some(100));
    click(&mut vcx, "image-viewer-zoom-out");
    vcx.simulate_keystrokes("right");
    assert_eq!(
        zoom(&mut vcx),
        Some(100),
        "a step shows the next picture fitted"
    );

    vcx.simulate_keystrokes("escape");
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
    assert!(composer_focused(&shell, &mut vcx), "the focus comes back");

    click(&mut vcx, "picture-12-0");
    click(&mut vcx, "image-viewer-close");
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(composer_focused(&shell, &mut vcx));
}

/// Edge case (a): an edit that drops the picture on show steps to one
/// that is left; deleting the message closes the viewer, and so does the
/// end of the session, without a panic and with the focus given back.
#[gpui::test]
fn deleting_or_editing_the_message_under_the_viewer(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;

    let (shell, mut vcx, models, _, row) = with_pictures(cx, "trip", &["p0", "p1", "p2"], 0);
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));

    let mut edited = (*row).clone();
    edited.attachments = Arc::from(vec![picture("p0"), picture("p2")]);
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::new(edited),
        },
    );
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)), "p2, in p1's place");
    vcx.simulate_keystrokes("right");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 2)));

    apply(
        &models,
        &mut vcx,
        4,
        DeltaKind::MessageRemoved {
            window,
            key: row.key,
        },
    );
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
    assert!(composer_focused(&shell, &mut vcx));
    assert!(vcx.debug_bounds("picture-12-0").is_none());
}

/// Edge case (a), the session: its end closes the viewer.
#[gpui::test]
fn the_end_of_the_session_closes_the_viewer(cx: &mut TestAppContext) {
    let (shell, mut vcx, models, _, _) = with_pictures(cx, "trip", &["p0"], 0);
    click(&mut vcx, "picture-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
    assert!(
        vcx.debug_bounds("image-viewer-prev").is_none(),
        "one picture: no arrows"
    );
    apply(
        &models,
        &mut vcx,
        3,
        owncord_client::types::DeltaKind::SessionEnded,
    );
    assert_eq!(viewer(&shell, &mut vcx), None);
    assert!(vcx.debug_bounds("image-viewer").is_none());
}

/// Waits, in real time, until `name` is no longer drawn.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn gone_soon(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    for _ in 0..300 {
        vcx.run_until_parked();
        if vcx.debug_bounds(name).is_none() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Edge case (b): the window-size decode fails. The viewer keeps the
/// message-size picture and offers Retry image; nothing is fetched again
/// until it is pressed.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn a_failed_full_size_decode_keeps_the_small_one_and_retries_once(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, pics, _) = with_pictures(cx, "trip", &["p0"], 2);
    assert!(drawn_soon(&mut vcx, "picture-12-0"));
    // The row's own decode asks first, so it gets the fetch that works.
    for _ in 0..300 {
        if pics.fetched() == 1 {
            break;
        }
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(pics.fetched(), 1);
    click(&mut vcx, "picture-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
    assert!(drawn_soon(&mut vcx, "image-viewer-full-failed"));
    assert!(
        drawn_soon(&mut vcx, "image-viewer-picture"),
        "the small one stays"
    );
    assert_eq!(pics.fetched(), 2);
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(pics.fetched(), 2, "no fetch loop");

    pics.fail_from.store(0, std::sync::atomic::Ordering::SeqCst);
    click(&mut vcx, "image-viewer-retry");
    assert!(gone_soon(&mut vcx, "image-viewer-full-failed"));
    assert_eq!(pics.fetched(), 3);
    assert!(vcx.debug_bounds("image-viewer-picture").is_some());
}

/// An image link the user let load joins the message's pictures; it has
/// Open original and Save, and on Linux, whose clipboard takes no
/// images (G-455), its Copy copies the link while an attachment has none.
#[gpui::test]
fn an_image_link_steps_with_the_attachments_and_opens_in_the_browser(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) =
        with_pictures(cx, "look https://i.example.net/cat.png", &["p0"], 0);
    // The picture's box changes to its own size once it decodes.
    assert!(drawn_soon(&mut vcx, "external-open-12-0"));
    assert!(width_soon(&mut vcx, "external-open-12-0", px(64.)));
    click(&mut vcx, "external-open-12-0");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)));
    assert!(vcx.debug_bounds("image-viewer-open").is_some());
    assert!(vcx.debug_bounds("image-viewer-save").is_some());
    if cfg!(target_os = "linux") {
        click(&mut vcx, "image-viewer-copy");
        let copied = vcx.read_from_clipboard().and_then(|c| c.text());
        assert_eq!(copied.as_deref(), Some("https://i.example.net/cat.png"));
    }
    vcx.simulate_keystrokes("left");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 2)));
    assert_eq!(
        vcx.debug_bounds("image-viewer-copy").is_none(),
        cfg!(target_os = "linux")
    );
    vcx.simulate_keystrokes("right");
    click(&mut vcx, "image-viewer-open");
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://i.example.net/cat.png")
    );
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

/// UI-36: the channel's menu reads it, mutes it, sets its level and copies
/// its link; each entry shows the state of the moment it opens.
#[gpui::test]
fn the_channel_menu_reads_mutes_and_sets_the_level(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu =
        |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.channel_menu(ch(2), cx));
    let items = menu(&mut vcx);
    assert_eq!(
        labels(&items),
        [
            "#games",
            "Mark as Read",
            "Mute Channel",
            "Notification Settings",
            "Copy Link"
        ]
    );
    assert!(!items[1].is_enabled(), "nothing to read");
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 3, 0, cx));
    let items = menu(&mut vcx);
    choose(&mut vcx, &items, &["Mark as Read"]);
    assert_eq!(sent.22.borrow().as_slice(), [vec![ch(2)]]);

    choose(&mut vcx, &items, &["Mute Channel", "For 1 Hour"]);
    let items = menu(&mut vcx);
    let unmute = &items[2];
    assert_eq!(unmute.label(), "Unmute Channel");
    assert!(unmute.detail_text().unwrap().starts_with("Until "));
    choose(&mut vcx, &items, &["Unmute Channel"]);

    let picked = |items: &[owncord_ui::kit::MenuItem]| {
        let on = items[3].items().iter().filter(|i| i.is_picked());
        on.map(|i| i.label().to_owned()).collect::<Vec<_>>()
    };
    let items = menu(&mut vcx);
    assert_eq!(items[2].label(), "Mute Channel");
    assert_eq!(picked(&items), ["Use Server Default (Only @mentions)"]);
    choose(&mut vcx, &items, &["Notification Settings", "Nothing"]);
    assert_eq!(picked(&menu(&mut vcx)), ["Nothing"]);

    choose(&mut vcx, &items, &["Copy Link"]);
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(
        copied.as_deref(),
        Some("owncord://channel/2?host=chat.example%3A8443")
    );
    // A voice row has a menu only while it shows a mention.
    let voice = |vcx: &mut VisualTestContext| {
        labels(&shell.read_with(vcx, |s, cx| s.channel_menu(ch(10), cx)))
    };
    assert!(voice(&mut vcx).is_empty());
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 10, 4, 1, cx));
    assert_eq!(voice(&mut vcx), ["Lounge", "Mark as Read"]);
}

/// The menu opens on a right click, its submenu from the keyboard.
#[gpui::test]
fn the_channel_menu_opens_and_works_from_the_keyboard(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    right_click(&mut vcx, "channel-2");
    // Mark as Read is greyed out, so the first entry is Mute Channel.
    vcx.simulate_keystrokes("down right enter");
    vcx.run_until_parked();
    let muted = |vcx: &mut VisualTestContext| {
        models.read_with(vcx, |m, cx| m.muted(session(), ch(2), cx).is_some())
    };
    assert!(muted(&mut vcx));
}

/// Folding a category hides its quiet channels, keeps those that need the
/// user, and Alt+Down passes it over.
#[gpui::test]
fn a_folded_category_keeps_what_needs_the_user(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let text =
        owncord_viewmodel::GroupKey::Category(owncord_client::types::CategoryId::new(1).unwrap());
    let drawn = |vcx: &mut VisualTestContext| {
        let names = [
            "channel-1",
            "channel-2",
            "channel-3",
            "channel-10",
            "channel-11",
        ];
        names.map(|n| vcx.debug_bounds(n).is_some())
    };
    let at = bounds(&mut vcx, "category-cat:1").center();
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(
        drawn(&mut vcx),
        [true, false, false, true, true],
        "the open one stays"
    );

    vcx.update(|_, cx| {
        fixtures::set_unread(&models, session(), 2, 1, 0, cx);
        fixtures::set_unread(&models, session(), 3, 1, 0, cx);
    });
    models.update(&mut vcx, |m, cx| {
        let key = m.server_key(session(), cx).cloned().unwrap();
        m.notify_levels
            .clone()
            .update(cx, |l, cx| l.mute(&key, ch(3), None, cx));
    });
    vcx.run_until_parked();
    assert_eq!(
        drawn(&mut vcx),
        [true, true, false, true, true],
        "a muted one is quiet"
    );

    let menu =
        |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, cx| s.category_menu(&text, cx));
    let items = menu(&mut vcx);
    assert_eq!(
        labels(&items),
        [
            "Mark Category as Read",
            "Expand Category",
            "Collapse All Categories",
            "Expand All Categories"
        ]
    );
    choose(&mut vcx, &items, &["Mark Category as Read"]);
    assert_eq!(sent.22.borrow().as_slice(), [vec![ch(2), ch(3)]]);
    vcx.simulate_keystrokes("alt-down");
    assert_eq!(
        open_channel(&shell, &mut vcx),
        Some(ch(1)),
        "all are folded"
    );

    choose(&mut vcx, &items, &["Collapse All Categories"]);
    assert_eq!(
        drawn(&mut vcx),
        [true, true, false, true, false],
        "a room with people in it stays"
    );
    choose(&mut vcx, &items, &["Expand Category"]);
    assert_eq!(drawn(&mut vcx), [true, true, true, true, false]);
    assert_eq!(labels(&menu(&mut vcx))[1], "Collapse Category");
    choose(&mut vcx, &items, &["Expand All Categories"]);
    assert_eq!(drawn(&mut vcx), [true; 5]);
}

/// A message that was not sent says why under it, with Retry and Delete;
/// one too old to send again has only Delete (UI-50).
#[gpui::test]
fn a_failed_message_says_why_and_can_be_retried_or_deleted(cx: &mut TestAppContext) {
    use owncord_client::types::{
        DeltaGroup, DeltaKind, FailReason, MessageKey, Rev, RowState, WindowKey, WsErrorCode,
    };
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let id = |n: u8| ClientMessageId::new(1_800_000_000_000, [n; 16]).expect("a valid message id");
    let echo = |n: u8, state: RowState| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
        row.key = MessageKey::Local(id(n));
        row.client_message_id = Some(id(n));
        row.state = state;
        Arc::new(row)
    };
    let apply = |vcx: &mut VisualTestContext, rev: u64, kind: DeltaKind| {
        vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![kind]), cx);
            });
        });
        vcx.run_until_parked();
    };
    let window = WindowKey(ch(fixtures::GENERAL));
    let slow = RowState::Failed(FailReason::Refused(Some(WsErrorCode::SlowMode)));
    apply(
        &mut vcx,
        2,
        DeltaKind::MessagesAppended {
            window,
            rows: vec![
                echo(1, slow),
                echo(2, RowState::Failed(FailReason::Expired)),
            ],
        },
    );
    assert!(vcx.debug_bounds("send-failed-11").is_none(), "a sent one");
    let (first, second) = (
        bounds(&mut vcx, "message-row-12"),
        bounds(&mut vcx, "message-row-13"),
    );
    assert!(bounds(&mut vcx, "send-failed-12").bottom() <= first.bottom());
    assert!(
        first.bottom() <= second.top(),
        "the taller row was measured"
    );

    click(&mut vcx, "send-retry-12");
    assert_eq!(sent.20.borrow().as_slice(), [("retry", id(1))]);
    apply(
        &mut vcx,
        3,
        DeltaKind::MessageReplaced {
            window,
            row: echo(1, RowState::Pending),
        },
    );
    assert!(vcx.debug_bounds("send-failed-12").is_none(), "on its way");

    assert!(vcx.debug_bounds("send-retry-13").is_none(), "too old");
    click(&mut vcx, "send-delete-13");
    assert_eq!(sent.20.borrow().last(), Some(&("delete", id(2))));
}

#[path = "shell/unread.rs"]
mod unread;

#[path = "shell/limits.rs"]
mod limits;

#[path = "shell/call.rs"]
mod call;
#[path = "shell/ended.rs"]
mod ended;
#[path = "shell/outcomes.rs"]
mod outcomes;
#[path = "shell/pins.rs"]
mod pins;
#[path = "shell/rows.rs"]
mod rows;

#[path = "shell/kinds.rs"]
mod kinds;

#[path = "shell/keys.rs"]
mod keys;

#[path = "shell/select.rs"]
mod select;

#[path = "shell/server_menu.rs"]
mod server_menu;

#[path = "shell/uploads.rs"]
mod uploads;

/// A click on the picture in the viewer zooms to 300% and back; the end of
/// a drag is no click.
#[gpui::test]
fn a_click_in_the_viewer_zooms_and_a_drag_does_not(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1"], 0);
    click(&mut vcx, "picture-12-0");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let zoom = |vcx: &mut VisualTestContext| vcx.update(|_, cx| shell.read(cx).viewer_zoom(cx));
    click(&mut vcx, "image-viewer-picture");
    assert_eq!(zoom(&mut vcx), Some(300));
    let from = gpui::point(px(640.), px(360.));
    vcx.simulate_mouse_down(from, gpui::MouseButton::Left, gpui::Modifiers::default());
    let to = from + gpui::point(px(30.), px(0.));
    vcx.simulate_mouse_move(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    vcx.simulate_mouse_up(to, gpui::MouseButton::Left, gpui::Modifiers::default());
    assert_eq!(zoom(&mut vcx), Some(300), "that was a drag");
    vcx.simulate_click(from, gpui::Modifiers::default());
    assert_eq!(zoom(&mut vcx), Some(100));
}

/// Edge case (a): a picture marked as a spoiler is covered and not loaded
/// until its cover is clicked. The viewer leaves it out among the others,
/// and shows it alone when opened on it.
#[gpui::test]
fn a_spoiler_picture_is_covered_and_opens_alone(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "SPOILER_p1", "p2"], 0);
    assert!(vcx.debug_bounds("picture-spoiler-12-1").is_some());
    assert!(vcx.debug_bounds("picture-12-1").is_none());
    click(&mut vcx, "picture-12-2");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 2)), "p0 and p2");
    vcx.simulate_keystrokes("escape");

    click(&mut vcx, "picture-spoiler-12-1");
    assert_eq!(viewer(&shell, &mut vcx), None, "the first click reveals");
    assert!(vcx.debug_bounds("picture-spoiler-12-1").is_none());
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((0, 1)));
}

/// A right click on a picture opens the picture's menu, in the message and
/// in the viewer; next to it, the message's.
#[allow(clippy::disallowed_methods)] // The decode runs in real time.
#[gpui::test]
fn a_right_click_on_a_picture_opens_its_menu(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "https://i.example.net/cat.png", &[], 0);
    // The box takes the picture's own size once it is there; a menu open at
    // that moment would close (G-575).
    let loaded = |vcx: &mut VisualTestContext| {
        assert!(drawn_soon(vcx, "external-open-12-0"));
        bounds(vcx, "external-open-12-0").size == size(px(64.), px(48.))
    };
    for _ in 0..300 {
        if loaded(&mut vcx) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(loaded(&mut vcx));
    let right = |vcx: &mut VisualTestContext, at: gpui::Point<Pixels>| {
        vcx.simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::default());
        vcx.simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::default());
        vcx.run_until_parked();
    };
    let copy_link = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new())));
        // Copy Image comes first where the clipboard takes images.
        let presses = if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            1
        } else {
            2
        };
        for _ in 0..presses {
            vcx.simulate_keystrokes("down");
        }
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        vcx.update(|_, cx| cx.read_from_clipboard().and_then(|i| i.text()))
    };
    let at = bounds(&mut vcx, "external-open-12-0").center();
    right(&mut vcx, at);
    let url = Some("https://i.example.net/cat.png".to_owned());
    assert_eq!(copy_link(&mut vcx), url);
    let said = vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].message, "Link copied");

    click(&mut vcx, "external-open-12-0");
    assert!(viewer(&shell, &mut vcx).is_some());
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let at = bounds(&mut vcx, "image-viewer-picture").center();
    right(&mut vcx, at);
    assert_eq!(copy_link(&mut vcx), url);
    assert!(viewer(&shell, &mut vcx).is_some(), "still open");
}

/// Replaces row 12 with a sticker message of `id`.
fn show_sticker(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    row: &owncord_client::types::MessageRow,
    rev: u64,
    id: Option<i64>,
) {
    use owncord_client::types::{DeltaKind, MessageSticker};
    let mut row = row.clone();
    row.set_content("[Sticker: Wave]");
    row.sticker = Some(MessageSticker {
        id,
        name: "Wave".into(),
    });
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        models,
        vcx,
        rev,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::new(row),
        },
    );
}

/// A sticker message shows its image alone in a 160 px box; edge case (a):
/// one whose sticker was deleted before it was read shows the grey line and
/// fetches nothing.
#[gpui::test]
fn a_sticker_message_shows_its_image_or_that_it_was_deleted(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, row) = with_pictures(cx, "hi", &[], 0);
    show_sticker(&models, &mut vcx, &row, 3, Some(3));
    let b = bounds(&mut vcx, "sticker-12");
    assert_eq!((b.size.width, b.size.height), (px(160.), px(160.)));
    assert_eq!(pics.fetched(), 1);

    show_sticker(&models, &mut vcx, &row, 4, None);
    assert!(vcx.debug_bounds("sticker-12").is_none());
    let line = bounds(&mut vcx, "sticker-deleted-12");
    assert!(line.size.height < px(40.));
    assert_eq!(pics.fetched(), 1);
}

/// Edge case (b): a sticker deleted after its message was loaded. The server
/// answers 404: the grey line shows and the row keeps its height.
#[gpui::test]
fn a_sticker_gone_from_the_server_keeps_the_rows_height(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, row) = with_pictures(cx, "hi", &[], 0);
    pics.no_stickers
        .store(true, std::sync::atomic::Ordering::SeqCst);
    show_sticker(&models, &mut vcx, &row, 3, Some(3));
    let before = bounds(&mut vcx, "message-row-12").size.height;
    assert!(drawn_soon(&mut vcx, "sticker-deleted-12"));
    assert_eq!(bounds(&mut vcx, "message-row-12").size.height, before);
    assert_eq!(pics.fetched(), 1, "not asked again on a redraw");
}

/// A big picture comes as the server's preview in the message and as the
/// file itself in the viewer; edge case: a server that makes no previews is
/// asked for the file in both.
#[gpui::test]
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn a_big_picture_loads_as_the_servers_preview_in_a_message(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, ServerPolicies};
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "trip", &["p0"], 0);
    let paths = |pics: &Pics| pics.paths.lock().unwrap().clone();
    for _ in 0..300 {
        vcx.run_until_parked();
        if !paths(&pics).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(paths(&pics), ["/api/v1/files/p0/thumb"]);
    click(&mut vcx, "picture-12-0");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    assert_eq!(paths(&pics)[1..], ["/api/v1/files/p0"]);
    vcx.simulate_keystrokes("escape");

    let mut policies = ServerPolicies::default();
    policies.upload.thumbnails = false;
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::PoliciesChanged {
            policies: Arc::new(policies),
        },
    );
    vcx.update(|w, _| w.refresh());
    // The fetch runs on the real runtime, outside the test clock.
    for _ in 0..300 {
        vcx.run_until_parked();
        if paths(&pics).len() > 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(paths(&pics)[2..], ["/api/v1/files/p0"]);
}

/// Lets `seconds` pass on the test clock in steps, with real time between
/// them for the frames decoded on the runtime's threads.
#[expect(
    clippy::disallowed_methods,
    reason = "the frames are decoded on real runtime threads, outside the test clock"
)]
fn pass(vcx: &mut VisualTestContext, seconds: u32) {
    for _ in 0..seconds * 2 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(500));
        vcx.run_until_parked();
    }
}

/// A GIF plays while it is on screen (UI-24) and stops after ten seconds; its
/// play button plays it again, its pause button stops it, and neither opens
/// the viewer.
#[gpui::test]
fn a_gif_plays_for_ten_seconds_and_its_button_plays_it_again(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    pass(&mut vcx, 5);
    assert!(vcx.debug_bounds("picture-12-0-moving").is_some());
    assert!(vcx.debug_bounds("picture-12-0-play").is_none());
    pass(&mut vcx, 8);
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());

    click(&mut vcx, "picture-12-0-play");
    assert!(vcx.debug_bounds("picture-12-0-moving").is_some());
    pass(&mut vcx, 2);
    click(&mut vcx, "picture-12-0-pause");
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    assert_eq!(viewer(&shell, &mut vcx), None);
    click(&mut vcx, "picture-12-0");
    assert!(
        vcx.debug_bounds("picture-12-0-moving").is_some(),
        "its middle plays it"
    );
}

/// Edge case: the window loses the focus while a GIF plays. It stands still,
/// takes no more frames, and goes on when the window is active again.
#[gpui::test]
fn a_gif_stands_still_while_the_window_is_not_active(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    pass(&mut vcx, 15);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}

/// With reduced motion a GIF shows its first frame and plays while hovered.
#[gpui::test]
fn reduced_motion_plays_a_gif_only_while_hovered(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, cx| {
        window.activate_window();
        cx.set_reduce_motion(true);
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-play"));
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    let at = bounds(&mut vcx, "picture-12-0").center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-still"));
}

/// With Animate GIFs off a GIF shows its first frame and plays while hovered.
#[gpui::test]
fn animate_gifs_off_plays_a_gif_only_while_hovered(cx: &mut TestAppContext) {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, cx| {
        window.activate_window();
        feat_chat::set_animate_gifs(false, cx);
        window.refresh();
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-play"));
    assert!(vcx.debug_bounds("picture-12-0-still").is_some());
    let at = bounds(&mut vcx, "picture-12-0").center();
    vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    vcx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, gpui::Modifiers::none());
    assert!(drawn_soon(&mut vcx, "picture-12-0-still"));

    vcx.update(|window, cx| {
        feat_chat::set_animate_gifs(true, cx);
        window.refresh();
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}

/// Edge case: a GIF scrolls off screen while it plays. It is not decoded any
/// more, and plays anew when it comes back.
#[gpui::test]
fn a_gif_scrolled_away_plays_again_on_its_return(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (_, mut vcx, models, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
    let at = bounds(&mut vcx, "picture-12-0").center();
    let texts: Vec<String> = (0..53).map(|n| format!("line {n}")).collect();
    let window = WindowKey(ch(fixtures::GENERAL));
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts)[13..].to_vec();
    apply(
        &models,
        &mut vcx,
        3,
        DeltaKind::MessagesAppended { window, rows },
    );
    assert!(vcx.debug_bounds("picture-12-0").is_none(), "off screen");
    pass(&mut vcx, 15);
    for _ in 0..60 {
        if vcx.debug_bounds("picture-12-0").is_some() {
            break;
        }
        vcx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(60.))),
            ..Default::default()
        });
        vcx.run_until_parked();
    }
    assert!(vcx.debug_bounds("picture-12-0").is_some());
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(200.))),
        ..Default::default()
    });
    assert!(drawn_soon(&mut vcx, "picture-12-0-moving"));
}

fn edit_text(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<String> {
    vcx.read_entity(shell, |s, cx| {
        s.edit_field().map(|f| f.value(cx).to_string())
    })
}

fn box_text(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.composer().value(cx).to_string())
}

#[gpui::test]
fn an_edit_scrolled_out_of_view_keeps_its_typing(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    let texts: Vec<String> = (0..52).map(|n| format!("line {n}")).collect();
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts)[12..].to_vec();
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessagesAppended { window, rows },
    );
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    vcx.simulate_input("still here");
    vcx.run_until_parked();
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with("still here"));
    assert_eq!(box_text(&shell, &mut vcx), "");
}

#[gpui::test]
fn deleting_the_edited_message_closes_the_edit(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MessageKey};
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    let window = WindowKey(ch(fixtures::GENERAL));
    let key = MessageKey::Server(row_id(11));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessageRemoved { window, key },
    );
    assert_eq!(edit_text(&shell, &mut vcx), None);
    assert!(
        toast_texts(&mut vcx)
            .iter()
            .any(|t| t == "The message you were editing was deleted")
    );
    vcx.simulate_input("x");
    assert_eq!(box_text(&shell, &mut vcx), "x");
}

#[gpui::test]
fn a_changed_edit_left_behind_comes_back(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" draft");
    for channel in [2, fixtures::GENERAL] {
        vcx.update(|window, cx| {
            shell.update(cx, |s, cx| s.select_channel(ch(channel), cx));
            window.refresh();
        });
        vcx.run_until_parked();
    }
    assert_eq!(edit_text(&shell, &mut vcx), None);
    vcx.simulate_keystrokes("up");
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with(" draft"));

    vcx.simulate_keystrokes("escape up");
    assert!(!edit_text(&shell, &mut vcx).unwrap().ends_with(" draft"));
}

#[gpui::test]
fn an_unconfirmed_edit_opens_again_with_its_text(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    sent.15.set(Some(ActionOutcome::Unconfirmed));
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(edit_text(&shell, &mut vcx).unwrap().ends_with(" again"));
    assert!(vcx.debug_bounds("edit-error").is_some());
}

#[gpui::test]
fn emptying_a_caption_keeps_the_picture(cx: &mut TestAppContext) {
    use owncord_client::types::DeltaKind;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.attachments = Arc::from(vec![picture("a1")]);
    let row = Arc::new(row);
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(
        &models,
        &mut vcx,
        2,
        DeltaKind::MessageReplaced {
            window,
            row: Arc::clone(&row),
        },
    );
    vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&row, window, cx)));
    vcx.run_until_parked();
    vcx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.edit_field().unwrap().set_value("", window, cx);
            s.save_edit(window, cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(
        sent.7.borrow().last().unwrap().2,
        MessageAction::Edit {
            content: String::new()
        }
    );
}

#[gpui::test]
fn enter_sends_once_the_caret_has_left_the_suggested_word(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.simulate_input("hello @");
    vcx.run_until_parked();
    let listed = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&shell, |s, cx| {
            s.message_box().read(cx).autocomplete_rows().is_some()
        })
    };
    assert!(listed(&mut vcx));
    vcx.simulate_keystrokes("home");
    vcx.run_until_parked();
    assert!(!listed(&mut vcx));
    vcx.simulate_keystrokes("enter");
    assert_eq!(sent.0.borrow().len(), 1);
}

#[gpui::test]
fn a_refused_follow_says_so(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    sent.15.set(Some(ActionOutcome::NotSent));
    click(&mut vcx, "thread-follow");
    assert!(toast_texts(&mut vcx).iter().any(|t| t == "Not connected"));
}

/// A key in the composer draws neither the sidebar, the member list nor the
/// messages again; a change they show does.
#[gpui::test]
fn the_heavy_parts_are_drawn_again_only_on_a_change(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let draws = |vcx: &mut VisualTestContext| vcx.read_entity(&shell, |s, cx| s.draws(cx));
    vcx.simulate_input("h");
    let typed = draws(&mut vcx);
    vcx.simulate_input("ello there");
    assert_eq!(draws(&mut vcx), typed);

    let typing = owncord_client::types::DeltaKind::TypingChanged {
        channel: ch(fixtures::GENERAL),
        users: vec![owncord_client::types::UserId::new(2).unwrap()].into(),
    };
    apply(&models, &mut vcx, 90, typing);
    let changed = draws(&mut vcx);
    assert!(
        changed.iter().zip(typed).all(|(now, was)| *now > was),
        "{typed:?} {changed:?}"
    );
}

/// A display name that begins with the username would find the same member
/// again in the text a pick put in.
#[gpui::test]
fn a_pick_shuts_the_list_until_the_text_there_changes(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, MemberRow, UserId};

    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = MemberRow::new(UserId::new(2).unwrap(), "fox").with_display_name(Some("fox cooper"));
    let delta = DeltaKind::MemberChanged { row: Arc::new(row) };
    apply(&models, &mut vcx, 90, delta);
    vcx.simulate_input("hey @fo");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "hey @fox ");
    assert_eq!(rows(&shell, &mut vcx), None);
    assert!(sent.0.borrow().is_empty());

    // A letter typed and taken back leaves the pick as it was.
    vcx.simulate_input("x");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None);

    // Taking the space away edits the pick: the list is back.
    vcx.simulate_keystrokes("backspace");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), Some(vec!["@fox".to_owned()]));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.0.borrow().last().map(|(_, _, t)| t.clone());
    assert_eq!(last.as_deref(), Some("hey <@2> "));
}

/// Typing after a press in the thread is for the thread, not the channel.
#[gpui::test]
fn typing_after_a_press_in_the_thread_goes_to_its_box(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-title");
    vcx.simulate_input("sure");
    vcx.run_until_parked();
    assert_eq!(box_text(&shell, &mut vcx), "");
    let (thread, typed) = vcx.read_entity(&shell, |s, cx| {
        let panel = s.thread_panel().read(cx);
        (panel.thread(), panel.composer().value(cx).to_string())
    });
    assert_eq!(typed, "sure");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let last = sent.0.borrow().last().map(|(_, c, t)| (*c, t.clone()));
    assert_eq!(last, thread.map(|c| (c, "sure".to_owned())));
}

/// Ctrl+K with nothing typed starts with where the user was before, so
/// Enter goes back.
#[gpui::test]
fn ctrl_k_and_enter_go_back(cx: &mut TestAppContext) {
    let (shell, _, mut vcx) = open(cx, size(px(1280.), px(720.)));
    let jump = |query: &str, vcx: &mut VisualTestContext| {
        vcx.simulate_keystrokes("ctrl-k");
        vcx.simulate_input(query);
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
    };
    jump("music", &mut vcx);
    jump("games", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
    jump("", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(3)));
    jump("", &mut vcx);
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
}

/// Lets the app and the picture threads run for `ticks` of 50 ms.
#[expect(
    clippy::disallowed_methods,
    reason = "the pictures load on real runtime threads, outside the test clock"
)]
fn run_for(vcx: &mut VisualTestContext, ticks: usize) {
    for _ in 0..ticks {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Three photos that do not all fit the picture memory: the viewer keeps
/// what it shows and each is decoded for the window once.
#[gpui::test]
fn the_viewer_decodes_pictures_that_do_not_all_fit_only_once(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, pics, _) = with_pictures(cx, "trip", &["big0", "big1", "big2"], 0);
    vcx.simulate_resize(size(px(1920.), px(1200.)));
    // Half the budget, so three photos of a test's size are too many.
    vcx.update(|_, cx| feat_chat::set_pictures_in_view(false, cx));
    assert!(drawn_soon(&mut vcx, "picture-12-1"));
    click(&mut vcx, "picture-12-1");
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    let decodes = |path: &str| {
        let paths = pics.paths.lock().unwrap();
        paths.iter().filter(|p| *p == path).count()
    };
    let large = ["0", "1", "2"].map(|n| format!("/api/v1/files/big{n}"));
    for _ in 0..600 {
        if large.iter().all(|p| decodes(p) > 0) {
            break;
        }
        run_for(&mut vcx, 1);
    }
    run_for(&mut vcx, 100);
    assert_eq!(large.each_ref().map(|p| decodes(p)), [1, 1, 1]);
}

/// Close to tray drops the window and keeps the app: the closed window's
/// shell goes with it, so the next window's list hears of new messages.
#[gpui::test]
fn a_closed_windows_shell_is_let_go(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, Rev};

    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    assert!(vcx.debug_bounds("message-row-11").is_some());
    let closed = shell.downgrade();
    let (panel, dock, tray) = vcx.update(|_, cx| {
        let s = shell.read(cx);
        (
            s.thread_panel().downgrade(),
            s.dock().downgrade(),
            s.tray().downgrade(),
        )
    });
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();
    assert!(closed.upgrade().is_none(), "the closed shell is still held");
    assert!(panel.upgrade().is_none());
    assert!(dock.upgrade().is_none());
    assert!(tray.upgrade().is_none());

    let m = models.clone();
    let chat = Chat(Rc::new(Sent::default()));
    let (_shell, _, mut vcx) = owncord_ui::testing::open_window(cx, size, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    let rows = fixtures::messages_with(fixtures::GENERAL, &["hello"; 13]);
    apply(
        &models,
        &mut vcx,
        Rev(2).0,
        DeltaKind::MessagesAppended {
            window: WindowKey(ch(fixtures::GENERAL)),
            rows: vec![Arc::clone(&rows[12])],
        },
    );
    assert!(
        vcx.debug_bounds("message-row-12").is_some(),
        "the new row is not shown"
    );
}

/// A new window on the same models, as after a trip to the tray.
fn reopen(
    cx: &mut TestAppContext,
    models: &Entity<ViewModels>,
    size: Size<Pixels>,
) -> (Entity<ServerShell>, VisualTestContext) {
    let m = models.clone();
    let chat = Chat(Rc::new(Sent::default()));
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, size, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    (shell, vcx)
}

/// Close to tray drops the window: what was half typed is there again in
/// the next one.
#[gpui::test]
fn half_typed_text_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    vcx.simulate_input("half a message");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    assert_eq!(composer_text(&shell, &mut vcx), "half a message");
}

#[gpui::test]
fn a_half_typed_edit_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    vcx.simulate_keystrokes("up");
    vcx.simulate_input(" again");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    vcx.simulate_keystrokes("up");
    vcx.run_until_parked();
    let text = vcx.read_entity(&shell, |s, cx| {
        s.edit_field().map(|f| f.value(cx).to_string())
    });
    assert!(text.unwrap().ends_with(" again"));
}

/// The thread's first message acts on a click as the rows do.
#[gpui::test]
fn a_link_in_the_thread_starter_opens(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaKind, Rev};

    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    let url = "https://example.com/vote";
    let mut starter =
        (*fixtures::messages_with(fixtures::GENERAL, &["a", "b", "c", url])[3]).clone();
    starter.thread = Some(ch(50));
    apply(
        &models,
        &mut vcx,
        Rev(3).0,
        DeltaKind::MessageReplaced {
            window: WindowKey(ch(fixtures::GENERAL)),
            row: Arc::new(starter),
        },
    );
    click(&mut vcx, "thread-chip-3");
    let b = bounds(&mut vcx, "thread-starter-text");
    let link = gpui::point(b.left() + px(20.), b.top() + px(10.));
    vcx.simulate_click(link, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(vcx.opened_url().as_deref(), Some(url));
}

#[gpui::test]
fn half_typed_text_in_a_thread_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(720.));
    let (shell, _, mut vcx, models) = open_with_models(cx, size);
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-title");
    vcx.simulate_input("half a reply");
    vcx.run_until_parked();
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (shell, mut vcx) = reopen(cx, &models, size);
    assert_eq!(thread_shown(&shell, &mut vcx), Some(ch(50)));
    let typed = vcx.read_entity(&shell, |s, cx| {
        let panel = s.thread_panel().read(cx);
        panel.composer().value(cx).to_string()
    });
    assert_eq!(typed, "half a reply");
}
