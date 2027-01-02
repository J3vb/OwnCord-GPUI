//! DM tabs, the Direct button and panel, and the DM popup (UI-12, D-131).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use feat_chat::{
    ChatActions, Dismissal, DmAction, DmDone, GroupCreated, RequestAccepted, SendAnswer,
    SendRejected, ServerShell,
};
use gpui::{
    App, AppContext as _, Bounds, Entity, Pixels, Size, TestAppContext, VisualTestContext, px, size,
};
use owncord_client::types::{
    ChannelId, DmRequestId, MessageAction, MessageId, PresenceChange, ReplyTo, SessionId, UserId,
    WindowKey,
};
use owncord_viewmodel::{ViewModels, VoiceControl, fixtures};

#[derive(Default)]
struct Sent(
    RefCell<Vec<(SessionId, ChannelId, String)>>,
    RefCell<Vec<(ChannelId, MessageId, MessageAction)>>,
    /// "Message" asks: (session, user).
    RefCell<Vec<(SessionId, UserId)>>,
    /// The DM changes asked for, in order.
    RefCell<Vec<(SessionId, DmAction)>>,
    /// Their answers, still to be given (oldest first): a change is in
    /// flight until a test answers it.
    RefCell<Vec<DmDone>>,
    /// The groups asked for: (session, recipients, name).
    RefCell<Vec<(SessionId, Vec<UserId>, String)>>,
    /// Their answers, still to be given (oldest first).
    RefCell<Vec<GroupCreated>>,
    /// The message request decisions asked for, in order: (session,
    /// request, `None` for an accept, else how it was turned away).
    RefCell<Vec<(SessionId, DmRequestId, Option<Dismissal>)>>,
    /// The answers of accepts, still to be given (oldest first).
    RefCell<Vec<RequestAccepted>>,
    /// The answers of the other decisions, still to be given (oldest first).
    RefCell<Vec<DmDone>>,
    /// The sidebar pins asked for, in order, and the answer to give.
    RefCell<Vec<(ChannelId, bool)>>,
    Cell<Option<owncord_client::types::ActionOutcome>>,
    /// The voice channels asked to join.
    RefCell<Vec<ChannelId>>,
    /// Typing signals asked for, in order.
    RefCell<Vec<ChannelId>>,
    /// How often the message requests were asked for again.
    Cell<u32>,
    /// Draft texts handed over to keep, in order.
    RefCell<Vec<(ChannelId, String)>>,
    /// Marks as read, in order.
    RefCell<Vec<Vec<ChannelId>>>,
    /// The messages replied to, in order.
    RefCell<Vec<(ChannelId, MessageId)>>,
    /// Calls joined from their row, in order.
    RefCell<Vec<ChannelId>>,
    /// People called, in order.
    RefCell<Vec<UserId>>,
    /// Video calls asked for, in order.
    RefCell<Vec<ChannelId>>,
);

struct Chat(Rc<Sent>);

impl ChatActions for Chat {
    fn search(
        &self,
        session: SessionId,
        _: owncord_client::types::SearchRequest,
        _: &mut App,
    ) -> gpui::Task<Result<owncord_client::types::SearchPage, owncord_client::types::SearchFailure>>
    {
        fixtures::here(session);
        gpui::Task::ready(Err(owncord_client::types::SearchFailure::Other))
    }
    fn send_message(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        self.0.0.borrow_mut().push((session, channel, text));
        Ok(SendAnswer::ready(Ok(())))
    }
    fn jump_to_message(&self, session: SessionId, _: WindowKey, _: MessageId, _: &mut App) {
        fixtures::here(session);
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
    fn set_presence(&self, session: SessionId, _: PresenceChange, _: &mut App) {
        fixtures::here(session);
    }
    fn retry_now(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn join_voice(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.0.12.borrow_mut().push(channel);
    }
    fn answer_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.0.18.borrow_mut().push(channel);
    }
    fn start_video_call(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.0.20.borrow_mut().push(channel);
    }
    fn call_person(&self, session: SessionId, user: UserId, _: &mut App) {
        fixtures::here(session);
        self.0.19.borrow_mut().push(user);
    }
    fn leave_voice(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
    }
    fn set_voice_control(&self, _: VoiceControl, _: &mut App) {}
    fn log_out(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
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
    fn send_reply(
        &self,
        session: SessionId,
        channel: ChannelId,
        text: String,
        to: ReplyTo,
        _: &mut App,
    ) -> Result<SendAnswer, SendRejected> {
        self.0.17.borrow_mut().push((channel, to.id));
        self.0.0.borrow_mut().push((session, channel, text));
        Ok(SendAnswer::ready(Ok(())))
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
    fn set_sidebar_pin(
        &self,
        session: SessionId,
        channel: ChannelId,
        pinned: bool,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.10.borrow_mut().push((channel, pinned));
        gpui::Task::ready(self.0.11.get())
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
    fn load_thread(
        &self,
        session: SessionId,
        _: ChannelId,
        _: &mut gpui::App,
    ) -> gpui::Task<owncord_client::types::JumpLanding> {
        fixtures::here(session);
        gpui::Task::ready(owncord_client::types::JumpLanding::Failed)
    }
    fn load_message(
        &self,
        session: SessionId,
        _: ChannelId,
        _: MessageId,
        _: &mut gpui::App,
    ) -> gpui::Task<Option<std::sync::Arc<owncord_client::types::MessageRow>>> {
        fixtures::here(session);
        gpui::Task::ready(None)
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
    fn retry_message(
        &self,
        session: SessionId,
        _: owncord_client::types::ClientMessageId,
        _: &mut gpui::App,
    ) {
        fixtures::here(session);
    }
    fn discard_message(
        &self,
        session: SessionId,
        _: owncord_client::types::ClientMessageId,
        _: &mut gpui::App,
    ) {
        fixtures::here(session);
    }
    fn keep_draft(
        &self,
        session: SessionId,
        channel: ChannelId,
        draft: owncord_client::types::SavedDraft,
        _: &mut App,
    ) {
        fixtures::here(session);
        self.0.15.borrow_mut().push((channel, draft.text));
    }
    fn mark_read(&self, session: SessionId, channels: Vec<ChannelId>, _: &mut App) {
        fixtures::here(session);
        self.0.16.borrow_mut().push(channels);
    }
    fn typing(&self, session: SessionId, channel: ChannelId, _: &mut App) {
        fixtures::here(session);
        self.0.13.borrow_mut().push(channel);
    }
    fn read_requests(&self, session: SessionId, _: &mut App) {
        fixtures::here(session);
        self.0.14.set(self.0.14.get() + 1);
    }
    fn message_action(
        &self,
        session: SessionId,
        channel: ChannelId,
        message: MessageId,
        action: MessageAction,
        _: &mut App,
    ) -> gpui::Task<Option<owncord_client::types::ActionOutcome>> {
        fixtures::here(session);
        self.0.1.borrow_mut().push((channel, message, action));
        gpui::Task::ready(Some(owncord_client::types::ActionOutcome::Done))
    }
    fn open_dm(&self, session: SessionId, user: UserId, _: &mut App) {
        self.0.2.borrow_mut().push((session, user));
    }
    fn dm_action(&self, session: SessionId, action: DmAction, done: DmDone, _: &mut App) {
        self.0.3.borrow_mut().push((session, action));
        self.0.4.borrow_mut().push(done);
    }
    fn create_group_dm(
        &self,
        session: SessionId,
        recipients: Vec<UserId>,
        name: String,
        done: GroupCreated,
        _: &mut App,
    ) {
        self.0.5.borrow_mut().push((session, recipients, name));
        self.0.6.borrow_mut().push(done);
    }
    fn accept_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        done: RequestAccepted,
        _: &mut App,
    ) {
        self.0.7.borrow_mut().push((session, request, None));
        self.0.8.borrow_mut().push(done);
    }
    fn dismiss_request(
        &self,
        session: SessionId,
        request: DmRequestId,
        how: Dismissal,
        done: DmDone,
        _: &mut App,
    ) {
        self.0.7.borrow_mut().push((session, request, Some(how)));
        self.0.9.borrow_mut().push(done);
    }
}

fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// The first DM's channel; DM `n` (0-based) is `DM + n`.
const DM: i64 = 100;

struct Rig {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

/// A shell of `window` size with `dms` open DMs ("ann0", "ann1", ...; the
/// last one is the most recent, so it is listed first).
fn open(cx: &mut TestAppContext, window: Size<Pixels>, dms: i64) -> Rig {
    let rows = (0..dms)
        .rev()
        .map(|n| fixtures::dm(DM + n, &format!("ann{n}"), 2, &format!("hello {n}")))
        .collect();
    open_rows(cx, window, rows)
}

/// A shell of `window` size whose DM list is `rows` (most recent first).
fn open_rows(
    cx: &mut TestAppContext,
    window: Size<Pixels>,
    rows: Vec<std::sync::Arc<owncord_client::types::DmRow>>,
) -> Rig {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = fixtures::models(cx);
        fixtures::load(&m, session(), 12, cx);
        // The DM list a ready brings: its first list only sets the tabs'
        // baseline, so nothing opens by itself.
        fixtures::set_dms(&m, session(), rows, cx);
        m
    });
    let sent = Rc::new(Sent::default());
    let chat = Chat(Rc::clone(&sent));
    let m = models.clone();
    let (shell, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
        cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
    });
    vcx.run_until_parked();
    Rig {
        shell,
        sent,
        models,
        vcx,
    }
}

impl Rig {
    fn bounds(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.vcx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} was not drawn"))
    }

    fn apply(&mut self, group: owncord_client::types::DeltaGroup) {
        let models = self.models.clone();
        self.vcx
            .update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        self.vcx.run_until_parked();
    }

    fn drawn(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        let b = self.bounds(name);
        self.click_at(b.center());
    }

    /// A click at `p`: the pointer arrives first, as it does for a person
    /// (GPUI judges "outside" by where the pointer last was).
    fn click_at(&mut self, p: gpui::Point<Pixels>) {
        self.vcx
            .simulate_mouse_move(p, None, gpui::Modifiers::none());
        self.vcx.simulate_click(p, gpui::Modifiers::none());
        self.vcx.run_until_parked();
    }

    /// Presses `keys` one after the other. A click by key comes when the
    /// key goes up.
    fn press(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            self.vcx.simulate_keystrokes(key);
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            self.vcx.simulate_event(gpui::KeyUpEvent { keystroke });
            self.vcx.run_until_parked();
        }
    }

    fn nav<R>(&mut self, f: impl FnOnce(&mut owncord_viewmodel::Navigator) -> R) -> R {
        let navigator = self
            .vcx
            .read_entity(&self.models, |m, _| m.navigator.clone());
        self.vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                cx.notify();
                f(n)
            })
        })
    }

    fn open_dm(&mut self) -> Option<ChannelId> {
        self.vcx
            .read_entity(&self.models, |m, cx| m.navigator.read(cx).open_dm())
    }

    fn tabs(&mut self) -> Vec<ChannelId> {
        self.vcx.read_entity(&self.models, |m, cx| {
            m.navigator.read(cx).dm_tabs().to_vec()
        })
    }

    /// Opens a tab for DM `n` without leaving it shown.
    fn open_tab(&mut self, n: i64) {
        self.nav(|nav| {
            nav.open_dm_popup(ch(DM + n));
        });
        self.vcx.run_until_parked();
    }
}

/// A click on a tab shows its popup and a second click minimises it; the
/// popup's conversation is the tab's.
#[gpui::test]
fn a_tab_click_shows_the_popup_and_a_second_click_minimises(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 3);
    assert!(
        r.drawn("direct-button"),
        "the Direct button is always there"
    );
    assert!(!r.drawn("dm-tab-0"), "no tab before a conversation opens");
    r.open_tab(0);
    r.open_tab(1);
    // Newest first: tab 0 is DM 1, tab 1 is DM 0; DM 1's popup is shown.
    assert_eq!(r.open_dm(), Some(ch(DM + 1)));
    assert!(r.drawn("dm-popup"));
    assert!(r.drawn("dm-tab-shown-0") && !r.drawn("dm-tab-shown-1"));

    r.click("dm-tab-1");
    assert_eq!(r.open_dm(), Some(ch(DM)));
    assert!(r.drawn("dm-tab-shown-1") && !r.drawn("dm-tab-shown-0"));
    let popup = r
        .shell
        .read_with(&r.vcx, |s, cx| s.dock().read(cx).popup_channel());
    assert_eq!(popup, Some(ch(DM)), "the popup swapped its conversation");

    r.click("dm-tab-1");
    assert_eq!(r.open_dm(), None, "a second click minimises");
    assert!(!r.drawn("dm-popup"));
    assert_eq!(r.tabs().len(), 2, "the tab stays");
}

/// The popup sits above the bottom bar, right-aligned to its tab, at its
/// size, and its composer sends to the DM.
#[gpui::test]
fn the_popup_is_anchored_to_its_tab_and_sends_to_the_dm(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.open_tab(0);
    r.open_tab(1);
    r.click("dm-tab-1");
    let (popup, tab, bar) = (
        r.bounds("dm-popup"),
        r.bounds("dm-tab-1"),
        r.bounds("user-bar"),
    );
    assert_eq!((popup.size.width, popup.size.height), (px(380.), px(470.)));
    assert!(popup.bottom() <= bar.origin.y, "above the bottom bar");
    assert!(
        (popup.right() - tab.right()).abs() < px(1.),
        "right-aligned to its tab: {popup:?} {tab:?}"
    );
    // Header: no call button, the three actions.
    for name in ["dm-popup-main", "dm-popup-minimise", "dm-popup-close"] {
        assert!(r.drawn(name), "{name}");
    }

    // The popup's composer has the focus and sends to its DM.
    r.vcx.simulate_input("hi there");
    let typed = r.sent.13.borrow().clone();
    assert!(typed.len() == 8 && typed.iter().all(|c| *c == ch(DM)));
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(
        r.sent.0.borrow().as_slice(),
        [(session(), ch(DM), "hi there".to_owned())]
    );
}

/// A reaction chip and the hover bar in the popup act in the DM, not in
/// the channel the main pane shows.
/// A "pinned a message" row in the DM popup is drawn as a pin line, but
/// its "pinned messages" is plain text: the pins panel is the main
/// channel's, not the DM's.
#[gpui::test]
fn a_popup_pin_row_has_no_pins_link(cx: &mut TestAppContext) {
    use owncord_client::types::{ChatMessageKind, DeltaGroup, DeltaKind, GroupEvent, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let row = fixtures::group_row(DM, 900, 2, ChatMessageKind::PinAdd, GroupEvent::default());
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(DM)),
                        rows: vec![row],
                    }],
                ),
                cx,
            );
        });
    });
    r.vcx.run_until_parked();
    let line = r.bounds("kind-row-0");
    assert!(r.bounds("dm-popup").contains(&line.center()));
    assert!(!r.drawn("kind-row-pins-0"));
}

/// The row of a call that `users` were in, which ended at `end`.
fn call_row(end: Option<&str>, users: &[i64]) -> std::sync::Arc<owncord_client::types::MessageRow> {
    use std::sync::Arc;

    use owncord_client::types::{CallLog, ChatMessageKind, GroupEvent, Timestamp};

    let row = fixtures::group_row(DM, 900, 2, ChatMessageKind::Call, GroupEvent::default());
    let mut row = (*row).clone();
    row.call = Some(Arc::new(CallLog {
        started_at: Timestamp("2026-12-22T10:00:00Z".into()),
        ended_at: end.map(|e| Timestamp(e.into())),
        participants: users.iter().map(|n| UserId::new(*n).unwrap()).collect(),
    }));
    Arc::new(row)
}

/// A running call's row offers Join; once the call ended the row has no
/// button and keeps its height, so the chat does not move.
#[gpui::test]
fn a_running_call_can_be_joined_from_its_row(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let window = WindowKey(ch(DM));
    r.apply(DeltaGroup::new(
        session(),
        Rev(2),
        vec![DeltaKind::MessagesAppended {
            window,
            rows: vec![call_row(None, &[2])],
        }],
    ));
    let live = r.bounds("kind-row-0");
    r.click("call-join-0");
    assert_eq!(*r.sent.18.borrow(), [ch(DM)]);

    let ended = call_row(Some("2026-12-22T10:05:00Z"), &[2]);
    r.apply(DeltaGroup::new(
        session(),
        Rev(3),
        vec![DeltaKind::MessageReplaced { window, row: ended }],
    ));
    assert!(!r.drawn("call-join-0"));
    assert_eq!(r.bounds("kind-row-0").size.height, live.size.height);
}

/// A long sentence wraps in the popup, beside its time.
#[gpui::test]
fn a_call_that_ended_stays_beside_its_time(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let row = call_row(Some("2026-12-22T10:01:00Z"), &[1, 2]);
    r.apply(DeltaGroup::new(
        session(),
        Rev(2),
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(DM)),
            rows: vec![row],
        }],
    ));
    let line = r.bounds("kind-row-0");
    let (text, time) = (r.bounds("kind-text-0"), r.bounds("kind-time-0"));
    assert!(text.right() <= time.left(), "{text:?} {time:?}");
    assert!(time.right() <= line.right(), "{time:?} {line:?}");
    assert!(text.size.height > px(30.), "two lines: {text:?}");
}

#[gpui::test]
fn the_popup_rows_act_in_the_dm(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, Reaction, ReactionAction, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    assert!(r.drawn("dm-popup"));
    let mut row = (*fixtures::messages(DM, 1)[0]).clone();
    row.reactions = Arc::new([Reaction {
        emoji: Arc::from("\u{1F44D}"),
        count: 1,
        me: true,
    }]);
    let message = row.server_id().unwrap();
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(DM)),
                        rows: vec![Arc::new(row)],
                    }],
                ),
                cx,
            );
        });
    });
    r.vcx.run_until_parked();
    // The hover bar acts in the DM too.
    let chip = r.bounds("reaction-chip-0");
    r.vcx
        .simulate_mouse_move(chip.center(), None, gpui::Modifiers::none());
    r.vcx.run_until_parked();
    r.click("hover-pin-0");
    r.click("reaction-chip-0");
    assert_eq!(
        r.sent.1.borrow().as_slice(),
        [
            (ch(DM), message, MessageAction::Pin { pinned: true }),
            (
                ch(DM),
                message,
                MessageAction::React {
                    emoji: "\u{1F44D}".into(),
                    action: ReactionAction::Remove,
                },
            ),
        ]
    );
}

/// Reply, the lists and edit in place work in the popup's own message box:
/// Escape ends the reply or the edit before it minimises the popup, and
/// minimising drops them.
#[gpui::test]
fn the_popup_replies_completes_and_edits_in_place(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let me = r
        .vcx
        .read_entity(&r.models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let id = |n: i64| MessageId::new(n).unwrap();
    let row = |n: i64, author: UserId| {
        let mut row = (*fixtures::messages(DM, 1)[0]).clone();
        (row.key, row.author) = (MessageKey::Server(id(n)), author);
        Arc::new(row)
    };
    let other = UserId::new(2).unwrap();
    assert_ne!(me, other);
    let (theirs, mine) = (row(901, other), row(902, me));
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(DM)),
                        rows: vec![Arc::clone(&theirs), Arc::clone(&mine)],
                    }],
                ),
                cx,
            );
        });
    });
    r.vcx.run_until_parked();
    let shell = r.shell.clone();
    let reply = |r: &mut Rig| {
        r.vcx
            .update(|window, cx| shell.update(cx, |s, cx| s.start_reply(&theirs, window, cx)));
        r.vcx.run_until_parked();
    };
    let gates = |r: &mut Rig| {
        r.vcx.read_entity(&shell, |s, cx| {
            let g = s.affordances_for(&theirs, cx);
            (g.reply, s.affordances_for(&mine, cx).edit)
        })
    };
    assert_eq!(gates(&mut r), (true, true));

    reply(&mut r);
    let (bar, popup) = (r.bounds("reply-bar"), r.bounds("dm-popup"));
    assert!(popup.contains(&bar.center()), "{bar:?} in {popup:?}");
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("reply-bar"));
    assert!(r.drawn("dm-popup"), "Escape ends the reply first");

    reply(&mut r);
    r.vcx.simulate_input(":thumbsu");
    r.vcx.run_until_parked();
    let list = r.bounds("autocomplete-0");
    assert!(popup.contains(&list.center()), "{list:?} in {popup:?}");
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("autocomplete-0") && r.drawn("reply-bar"));
    r.vcx.simulate_input("p");
    r.vcx.simulate_keystrokes("backspace");
    r.vcx.simulate_input(" :tad");
    r.vcx.run_until_parked();
    r.vcx.simulate_keystrokes("tab");
    r.vcx.run_until_parked();
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert_eq!(
        r.sent.17.borrow().as_slice(),
        [(ch(DM), id(901))],
        "sent as a reply in the DM"
    );
    let text = r.sent.0.borrow().last().unwrap().2.clone();
    assert!(text.trim_end().ends_with('\u{1F389}'), "{text}");
    assert!(!r.drawn("reply-bar"));

    // Up edits the newest own message here, not the main pane's.
    r.vcx.simulate_keystrokes("up");
    r.vcx.run_until_parked();
    let field = r.bounds("edit-field");
    assert!(popup.contains(&field.center()), "{field:?} in {popup:?}");
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("edit-field") && r.drawn("dm-popup"));
    r.vcx.simulate_keystrokes("up");
    r.vcx.simulate_input("!");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    let content = format!("{}!", mine.content);
    assert_eq!(
        r.sent.1.borrow().last().cloned(),
        Some((ch(DM), id(902), MessageAction::Edit { content }))
    );

    r.vcx.simulate_keystrokes("up");
    r.vcx.run_until_parked();
    assert!(r.drawn("edit-field"));
    r.click("dm-popup-minimise");
    let editing = r.vcx.read_entity(&shell, |s, _| s.editing());
    assert_eq!(editing, None, "minimising drops the edit");
    assert_eq!(gates(&mut r), (false, false), "no box shows the DM");
}

/// A dialog opened from the popup covers the window: a press on it outside
/// the popup's box leaves the popup shown.
#[gpui::test]
fn a_press_on_a_dialog_over_the_popup_keeps_it(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    r.vcx.update(|_, cx| {
        owncord_services::init_external_content(owncord_client::Consent::over(profiles), cx)
    });
    r.open_tab(0);
    let rows = fixtures::messages_with(DM, &["https://pics.example/a.png"]);
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(DM)),
                        rows: rows.to_vec(),
                    }],
                ),
                cx,
            );
        });
    });
    r.vcx.run_until_parked();

    r.click("external-load-0-0");
    let (popup, cancel) = (r.bounds("dm-popup"), r.bounds("external-consent-cancel"));
    assert!(!popup.contains(&cancel.center()), "{popup:?} {cancel:?}");
    r.click("external-consent-cancel");
    assert!(!r.drawn("external-consent-dialog"));
    assert!(r.drawn("dm-popup"), "the press was on the dialog");

    r.click_at(gpui::point(px(640.), px(200.)));
    assert!(!r.drawn("dm-popup"), "a click away still minimises");
}

/// Edge case: the emoji picker of the popup's box lies over and beside the
/// popup, so neither a pick, nor a press that closes the picker, nor its
/// Escape is a click away from the popup.
#[gpui::test]
fn the_popups_emoji_picker_does_not_minimise_it(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    r.click("dm-emoji-button");
    assert!(r.drawn("emoji-picker"));
    r.click("emoji-1");
    assert!(!r.drawn("emoji-picker"), "picked");
    assert!(r.drawn("dm-popup"));
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.sent.0.borrow().len(), 1, "the pick went to the DM's box");
    assert_eq!(r.sent.0.borrow()[0].1, ch(DM));

    r.click("dm-emoji-button");
    r.click_at(gpui::point(px(5.), px(100.)));
    assert!(!r.drawn("emoji-picker"));
    assert!(r.drawn("dm-popup"), "the press closed the picker only");
    r.click("dm-emoji-button");
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    assert!(!r.drawn("emoji-picker"));
    assert!(r.drawn("dm-popup"));
}

/// A timeout holds the viewer in a DM too: the popup's box takes nothing.
/// A channel that takes their messages again ends it.
#[gpui::test]
fn a_timeout_locks_the_popup(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, MemberTimeout, Rev, UserId};
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let set = |r: &mut Rig, rev, can_send, timeouts: Vec<MemberTimeout>| {
        let channels = fixtures::channels()
            .iter()
            .map(|c| {
                let mut c = (**c).clone();
                c.can_send = Some(can_send);
                std::sync::Arc::new(c)
            })
            .collect();
        let deltas = vec![
            DeltaKind::TimeoutsChanged {
                timeouts: timeouts.into(),
            },
            DeltaKind::ChannelTreeChanged { channels },
        ];
        let models = r.models.clone();
        r.vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), deltas), cx);
            });
        });
        r.vcx.run_until_parked();
    };
    let me = UserId::new(1).unwrap();
    let year_2100 = MemberTimeout::new(me, 4_102_444_800_000);
    set(&mut r, 2, false, vec![year_2100]);
    r.vcx.simulate_input("hi");
    r.vcx.simulate_keystrokes("enter");
    assert!(r.sent.0.borrow().is_empty());
    set(&mut r, 3, true, vec![year_2100]);
    r.vcx.simulate_input("hi");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(
        r.sent.0.borrow().as_slice(),
        [(session(), ch(DM), "hi".to_owned())]
    );
}

/// Escape in the popup minimises it; the main composer gets the focus back.
#[gpui::test]
fn escape_minimises_the_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    assert_eq!(r.open_dm(), Some(ch(DM)));
    r.vcx.simulate_keystrokes("escape");
    assert_eq!(r.open_dm(), None);
    assert!(!r.drawn("dm-popup"));
    r.vcx.run_until_parked();
    // Typing goes to the main pane's composer again.
    r.vcx.simulate_input("back");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(
        r.sent.0.borrow().as_slice(),
        [(session(), ch(fixtures::GENERAL), "back".to_owned())]
    );
}

/// What is typed in the popup is handed over to be kept as that DM's
/// draft, and a send leaves nothing to keep.
#[gpui::test]
fn the_popup_keeps_its_draft_until_the_send(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    r.vcx.simulate_input("yo");
    let last = |r: &Rig| r.sent.15.borrow().last().cloned();
    assert_eq!(last(&r), Some((ch(DM), "yo".to_owned())));
    let handed = r.sent.15.borrow().len();
    r.click("dm-popup-minimise");
    r.click("dm-tab-0");
    assert_eq!(r.sent.15.borrow().len(), handed, "a restore is no edit");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(last(&r), Some((ch(DM), String::new())));
}

/// The popup's header actions: "Open in the main chat" moves the DM to the
/// main pane and keeps its tab; "-" minimises; x closes the tab.
#[gpui::test]
fn the_popup_header_moves_minimises_and_closes(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.open_tab(0);
    r.open_tab(1);

    r.click("dm-popup-minimise");
    assert_eq!(r.open_dm(), None);
    assert_eq!(r.tabs().len(), 2);

    r.click("dm-tab-0");
    r.vcx.simulate_input("half typed");
    r.click("dm-popup-main");
    assert_eq!(r.open_dm(), None, "the popup folds");
    r.vcx.run_until_parked();
    let text = r
        .shell
        .read_with(&r.vcx, |s, cx| s.composer().value(cx).to_string());
    assert_eq!(text, "half typed", "the popup's draft moves with the DM");
    assert_eq!(r.tabs().len(), 2, "the tab stays");
    let (open, title) = r
        .shell
        .read_with(&r.vcx, |s, cx| (s.open_channel(), s.open_dm_title(cx)));
    assert_eq!(open, Some(ch(DM + 1)), "the DM is in the main pane");
    assert_eq!(
        title.as_deref(),
        Some("ann1"),
        "titled as a DM, not a channel"
    );

    // The DM in the main pane gets no second view in a popup.
    r.click("dm-tab-0");
    assert_eq!(r.open_dm(), None);
    r.click("dm-tab-1");
    r.click("dm-popup-close");
    assert_eq!(r.open_dm(), None);
    assert_eq!(r.tabs(), vec![ch(DM + 1)], "the tab closed");
}

/// A tab's x closes that tab and leaves the popup of another DM alone.
#[gpui::test]
fn a_tabs_x_closes_it_without_touching_the_shown_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.open_tab(0);
    r.open_tab(1);
    assert_eq!(r.open_dm(), Some(ch(DM + 1)));
    r.click("dm-tab-close-1");
    assert_eq!(r.tabs(), vec![ch(DM + 1)]);
    assert_eq!(
        r.open_dm(),
        Some(ch(DM + 1)),
        "the click did not reach the tab"
    );
    r.click("dm-tab-close-0");
    assert!(r.tabs().is_empty());
    assert_eq!(r.open_dm(), None, "closing the shown tab closes its popup");
}

/// A middle click closes a tab without opening it. From the keyboard the row
/// is one stop: arrows move, Enter opens, Delete and Backspace close, and
/// the next tab takes the closed one's place.
#[gpui::test]
fn tabs_close_with_a_middle_click_and_from_the_keyboard(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 4);
    for n in 0..4 {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    let (a, b, c, d) = (ch(DM + 3), ch(DM + 2), ch(DM + 1), ch(DM));
    let mut tabs = r.tabs();
    tabs.sort();
    assert_eq!(tabs, [d, c, b, a]);
    let tabs = r.tabs();

    let on_second = r.bounds("dm-tab-1").center();
    let none = gpui::Modifiers::none();
    r.vcx
        .simulate_mouse_down(on_second, gpui::MouseButton::Middle, none);
    r.vcx
        .simulate_mouse_up(on_second, gpui::MouseButton::Middle, none);
    r.vcx.run_until_parked();
    assert_eq!(r.tabs(), [tabs[0], tabs[2], tabs[3]]);
    assert_eq!(r.open_dm(), None, "closing is not opening");

    let key = |r: &mut Rig, k: &str| {
        r.vcx.simulate_keystrokes(k);
        r.vcx.run_until_parked();
    };
    let dock = r.shell.read_with(&r.vcx, |s, _| s.dock().clone());
    r.vcx
        .update(|w, cx| dock.update(cx, |d, cx| d.focus_tabs(w, cx)));
    key(&mut r, "right");
    key(&mut r, "delete");
    assert_eq!(r.tabs(), [tabs[0], tabs[3]], "the second one");
    key(&mut r, "backspace");
    assert_eq!(r.tabs(), [tabs[0]], "the one that took its place");
    key(&mut r, "right");
    key(&mut r, "enter");
    assert_eq!(r.open_dm(), Some(tabs[0]), "round the end to the only one");
}

/// Tabs that do not fit go behind "+N" with a menu: a pick makes the chat
/// the newest tab and shows its popup; "Close these tabs" closes the rest.
#[gpui::test]
fn tabs_that_do_not_fit_go_behind_a_plus_n_menu(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1100.), px(720.)), 8);
    for n in 0..8 {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    r.vcx.run_until_parked();
    // 1100 px: 6 + 300 + 6 for the user bar, and the buttons with their
    // gaps; three 200 px tabs fit.
    let names = [
        "dm-tab-0", "dm-tab-1", "dm-tab-2", "dm-tab-3", "dm-tab-4", "dm-tab-5", "dm-tab-6",
        "dm-tab-7",
    ];
    let shown: Vec<bool> = names.iter().map(|n| r.drawn(n)).collect();
    assert_eq!(shown, [true, true, true, false, false, false, false, false]);
    assert!(r.drawn("dm-tabs-more"));
    assert!(!r.drawn("dm-more-menu"));

    // Newest first: the hidden ones are DM 4 .. DM 0.
    r.click("dm-tabs-more");
    assert!(r.drawn("dm-more-menu"));
    assert!(r.drawn("dm-more-row-4") && !r.drawn("dm-more-row-5"));
    r.click("dm-more-row-0");
    assert_eq!(r.open_dm(), Some(ch(DM + 4)));
    assert_eq!(r.tabs()[0], ch(DM + 4), "the pick is the newest tab");
    assert!(!r.drawn("dm-more-menu"));

    r.click("dm-tabs-more");
    r.click("dm-more-close-all");
    assert_eq!(r.tabs().len(), 3, "only the visible tabs are left");
    assert!(!r.drawn("dm-tabs-more") && !r.drawn("dm-more-menu"));
}

/// The dot on "+N" says that a hidden conversation has news: not for a muted
/// one, but for a mention there.
#[gpui::test]
fn the_plus_n_dot_leaves_out_a_muted_conversation(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1000.), px(720.)), 6);
    let models = r.models.clone();
    let _levels = (r.vcx).update(|_, cx| ViewModels::follow_levels(&models, cx));
    for n in 0..6 {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    let news = |r: &mut Rig, unread, mentions| {
        r.vcx
            .update(|_, cx| fixtures::set_unread(&models, session(), DM, unread, mentions, cx));
        r.vcx.run_until_parked();
        r.drawn("dm-tabs-more-dot")
    };
    assert!(r.drawn("dm-tabs-more") && !news(&mut r, 0, 0));
    assert!(news(&mut r, 2, 0));
    let menu = r.dm_menu(DM);
    let mute = menu.iter().find(|i| i.label() == "Mute Conversation");
    let forever = mute.unwrap().items().last().unwrap().clone();
    r.vcx.update(|window, cx| forever.activate(window, cx));
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-tabs-more-dot"));
    assert!(news(&mut r, 3, 1));
}

/// Escape and a click outside close the "+N" menu.
#[gpui::test]
fn the_plus_n_menu_closes_on_escape_and_a_click_outside(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1000.), px(720.)), 6);
    for n in 0..6 {
        r.open_tab(n);
    }
    r.nav(|n| n.minimise_dm());
    r.click("dm-tabs-more");
    assert!(r.drawn("dm-more-menu"));
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("dm-more-menu"));
    r.click("dm-tabs-more");
    assert!(r.drawn("dm-more-menu"));
    let main = r.bounds("main-pane");
    r.vcx.simulate_click(main.center(), gpui::Modifiers::none());
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-more-menu"));
}

/// The Direct panel lists the chats most recent first, opens a popup on a
/// pick, and closes on Escape and on a click outside.
#[gpui::test]
fn the_direct_panel_lists_chats_and_opens_the_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 3);
    assert!(!r.drawn("direct-panel"));
    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
    let panel = r.bounds("direct-panel");
    assert_eq!(panel.size.width, px(330.));
    // As tall as its three chats, not the room above the bar.
    assert_eq!(panel.size.height, px(278.));
    let button = r.bounds("direct-button");
    assert!(panel.bottom() <= button.origin.y && (panel.right() - button.right()).abs() < px(1.));
    // Row 0 is the most recent chat (DM 2).
    let (r0, r1) = (r.bounds("direct-row-0"), r.bounds("direct-row-1"));
    assert!(r0.origin.y < r1.origin.y);

    r.click("direct-row-1");
    assert_eq!(r.open_dm(), Some(ch(DM + 1)), "second row is DM 1");
    assert!(!r.drawn("direct-panel"), "a pick closes the panel");
    assert!(r.drawn("dm-popup"));
    assert_eq!(r.tabs(), vec![ch(DM + 1)], "the pick got a tab");

    // Escape and an outside click close it.
    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("direct-panel"));
    r.click("direct-button");
    let main = r.bounds("main-pane");
    r.vcx.simulate_click(main.center(), gpui::Modifiers::none());
    r.vcx.run_until_parked();
    assert!(!r.drawn("direct-panel"));
    // A second click on the button closes an open panel (and the press
    // outside it does not reopen it).
    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
    r.click("direct-button");
    assert!(!r.drawn("direct-panel"));
}

#[gpui::test]
fn an_empty_direct_panel_says_so(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 0);
    r.click("direct-button");
    assert!(r.drawn("direct-empty"));
}

/// Below 800 px there are no tabs and no popup: the Direct button still
/// opens the panel, and a pick opens the DM in the main chat.
#[gpui::test]
fn a_narrow_window_opens_the_dm_in_the_main_chat(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(700.), px(600.)), 2);
    r.open_tab(0);
    assert!(!r.drawn("dm-tab-0"), "no tabs in a narrow window");
    assert!(!r.drawn("dm-popup"), "no popup in a narrow window");
    assert_eq!(r.open_dm(), None, "a popup nobody sees is not left open");
    let opened = r.nav(|n| n.main_channel());
    assert!(
        opened.is_some_and(|c| c.get() >= DM),
        "a DM opened while narrow goes to the main chat: {opened:?}"
    );

    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
    r.click("direct-row-0");
    let main = r.nav(|n| n.main_channel());
    assert_eq!(main, Some(ch(DM + 1)));
    assert_eq!(r.open_dm(), None);
    assert!(!r.drawn("direct-panel"));
    let open = r.shell.read_with(&r.vcx, |s, _| s.open_channel());
    assert_eq!(open, Some(ch(DM + 1)), "the main pane shows the DM");
}

/// The smallest window at 200 %: the Direct button is an icon beside the user
/// card, not a button over it. It still opens the panel.
#[gpui::test]
fn at_a_high_zoom_the_direct_button_leaves_the_user_card_free(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(320.), px(240.)), 1);
    let (card, button) = (r.bounds("user-bar"), r.bounds("direct-button"));
    assert!(button.left() >= card.right(), "{card:?} {button:?}");
    assert!(button.right() <= px(320.));
    r.click("direct-button");
    assert!(r.drawn("direct-panel"));
}

/// Widening a window with a popup open keeps it; narrowing folds it.
#[gpui::test]
fn narrowing_the_window_folds_the_popup(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    assert!(r.drawn("dm-popup"));
    r.vcx.simulate_resize(size(px(700.), px(600.)));
    r.vcx.run_until_parked();
    assert_eq!(r.open_dm(), None);
    assert!(!r.drawn("dm-popup") && !r.drawn("dm-tab-0"));
}

/// The Direct button counts the conversations' unread messages.
#[gpui::test]
fn the_direct_button_counts_what_is_unread(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    assert!(!r.drawn("direct-badge"));
    r.vcx.update(|_, cx| {
        let m = r.models.clone();
        fixtures::set_unread(&m, session(), DM, 2, 0, cx);
    });
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-badge"), "without a mention too");
    r.vcx.update(|_, cx| {
        let m = r.models.clone();
        fixtures::set_unread(&m, session(), DM + 1, 1, 3, cx);
    });
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-badge"));
}

/// A tab's second line is "typing..." while someone types, else the last
/// line; its badge counts the mentions, else the unread messages.
#[gpui::test]
fn a_tab_shows_typing_the_last_line_and_its_count(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    r.nav(|n| n.minimise_dm());
    let text = |r: &mut Rig| {
        r.shell
            .read_with(&r.vcx, |s, cx| s.dock().read(cx).tab_text(ch(DM), cx))
    };
    assert_eq!(text(&mut r), Some(("hello 0".to_owned(), 0)));
    r.vcx.update(|_, cx| {
        let m = r.models.clone();
        fixtures::set_unread(&m, session(), DM, 2, 1, cx);
        fixtures::set_typing(&m, session(), DM, &[2], cx);
    });
    r.vcx.run_until_parked();
    assert_eq!(text(&mut r), Some(("typing...".to_owned(), 1)));
    r.vcx.update(|_, cx| {
        let m = r.models.clone();
        fixtures::set_typing(&m, session(), DM, &[], cx);
    });
    r.vcx.run_until_parked();
    assert_eq!(text(&mut r), Some(("hello 0".to_owned(), 1)));
    r.vcx.update(|_, cx| {
        let m = r.models.clone();
        fixtures::set_unread(&m, session(), DM, 2, 0, cx);
    });
    r.vcx.run_until_parked();
    assert_eq!(text(&mut r), Some(("hello 0".to_owned(), 2)));
}

/// What the popup shows is read: it reports its scroll state to the
/// navigator like the main pane does.
#[gpui::test]
fn the_popup_reports_that_it_is_at_the_bottom(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let at_bottom = r.nav(|n| n.dm_at_bottom());
    assert!(!at_bottom, "no rows yet, so nothing is read");
    let rows = fixtures::messages(DM, 3);
    r.vcx.update(|_, cx| {
        let window = owncord_client::types::WindowKey(ch(DM));
        let kind = owncord_client::types::DeltaKind::WindowSnapshot {
            window,
            rev: owncord_client::types::Rev(200),
            rows,
            stale: false,
        };
        let group = owncord_client::types::DeltaGroup::new(
            session(),
            owncord_client::types::Rev(200),
            vec![kind],
        );
        r.models.update(cx, |m, cx| m.apply_group(group, cx));
    });
    r.vcx.run_until_parked();
    let at_bottom = r.nav(|n| n.dm_at_bottom());
    assert!(at_bottom, "a new popup opens at the live edge");
    let panes = r.nav(|n| n.visible_panes());
    assert_eq!(panes.open_dm, Some(ch(DM)));
    assert!(panes.dm_at_bottom);
}

#[path = "direct/blocked.rs"]
mod blocked;
#[path = "direct/chats.rs"]
mod chats;
#[path = "direct/drafts.rs"]
mod drafts;
#[path = "direct/groups.rs"]
mod groups;
#[path = "direct/heading.rs"]
mod heading;
#[path = "direct/height.rs"]
mod height;
#[path = "direct/long_lists.rs"]
mod long_lists;
#[path = "direct/new_message.rs"]
mod new_message;
#[path = "direct/partner.rs"]
mod partner;
#[path = "direct/people.rs"]
mod people;
#[path = "direct/requests.rs"]
mod requests;
#[path = "direct/resize.rs"]
mod resize;
#[path = "direct/tab_drag.rs"]
mod tab_drag;

/// A DM's call shows on its tab and its row in place of the last line, for
/// as long as it lasts.
#[gpui::test]
fn a_dms_call_marks_its_row(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.open_tab(1);
    r.nav(|n| n.minimise_dm());
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-call-mark-101"));
    r.vcx
        .update(|_, cx| fixtures::set_voice(&r.models, session(), DM + 1, &[2], cx));
    r.vcx.run_until_parked();
    assert!(r.drawn("dm-call-mark-101"), "on the tab");
    r.vcx
        .update(|_, cx| fixtures::set_voice(&r.models, session(), DM + 1, &[], cx));
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-call-mark-101"));
}

/// The popup says while the other person may not have accepted the user's
/// message request; no other conversation does.
#[gpui::test]
fn the_popup_says_that_a_request_waits(cx: &mut TestAppContext) {
    use owncord_client::types::CallsView;
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    let waiting = |r: &mut Rig, dms: &[ChannelId]| {
        let calls = CallsView {
            waiting: std::sync::Arc::from(dms),
            ..CallsView::default()
        };
        r.vcx
            .update(|_, cx| fixtures::set_calls(&r.models, session(), calls, cx));
        r.vcx.run_until_parked();
    };
    r.open_tab(1);
    waiting(&mut r, &[ch(DM)]);
    assert!(!r.drawn("dm-waiting"), "the other DM");
    waiting(&mut r, &[ch(DM), ch(DM + 1)]);
    assert!(r.drawn("dm-waiting"));
    r.click("dm-popup-main");
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-popup") && r.drawn("dm-waiting"), "main pane");
    waiting(&mut r, &[]);
    assert!(!r.drawn("dm-waiting"));
}

#[gpui::test]
fn a_menu_item_past_the_popup_runs_and_keeps_it(cx: &mut TestAppContext) {
    use std::sync::Arc;

    use owncord_client::types::{DeltaGroup, DeltaKind, MessageKey, Rev};

    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    let me = r
        .vcx
        .read_entity(&r.models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let mut mine = (*fixtures::messages(DM, 1)[0]).clone();
    mine.key = MessageKey::Server(MessageId::new(901).unwrap());
    mine.author = me;
    r.apply(DeltaGroup::new(
        session(),
        Rev(2),
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(DM)),
            rows: vec![Arc::new(mine)],
        }],
    ));
    // By the popup's left edge, so the menu is not over the popup's tab.
    let popup = r.bounds("dm-popup");
    let at = gpui::point(popup.left() + px(8.), r.bounds("message-row-0").center().y);
    assert!(popup.contains(&at), "the popup's row");
    r.vcx
        .simulate_mouse_down(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    r.vcx
        .simulate_mouse_up(at, gpui::MouseButton::Right, gpui::Modifiers::none());
    r.vcx.run_until_parked();
    // The Delete entry's row, at its left end: below the popup, off the tab.
    let delete = r.bounds("menu-key-Del");
    let at = gpui::point(popup.left() + px(40.), delete.center().y);
    let tab = r.bounds("dm-tab-0");
    assert!(
        !popup.contains(&at) && !tab.contains(&at),
        "{popup:?} {delete:?} {tab:?}"
    );
    // A frame is drawn while the button is held, as in the app.
    r.vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
    r.vcx
        .simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    r.vcx.run_until_parked();
    r.vcx
        .simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    r.vcx.run_until_parked();
    assert_eq!(r.open_dm(), Some(ch(DM)), "the press was on the menu");
    assert!(r.drawn("dm-popup"));
    assert!(r.drawn("delete-message-confirm"), "Delete ran");
}

/// Typing after a press in the popup is for the popup's conversation.
#[gpui::test]
fn typing_after_a_press_in_the_popup_goes_to_its_box(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_tab(0);
    r.click("dm-popup-header");
    r.vcx.simulate_input("hello");
    r.vcx.run_until_parked();
    let shell = r.shell.clone();
    let (main, popup) = r.vcx.read_entity(&shell, |s, cx| {
        (
            s.composer().value(cx).to_string(),
            s.dock().read(cx).composer().value(cx).to_string(),
        )
    });
    assert_eq!((main.as_str(), popup.as_str()), ("", "hello"));
}
