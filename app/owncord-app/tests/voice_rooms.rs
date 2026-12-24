//! The voice channel rows in the whole window (UI-65): timers, people
//! counts, the status line and its field, and dragging somebody to another
//! channel.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AppContext as _, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};
use owncord_app::window::shell::AppShell;
use owncord_client::types::{CallAction, ChannelId, ConnectionState, SessionId, UserId};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

const LOUNGE: &str = "voice-room-10";
const GAMES: &str = "voice-room-11";
const LOUNGE_STATUS: &str = "voice-room-status-10";
const GAMES_STATUS: &str = "voice-room-status-11";
const EDITOR: &str = "voice-room-editor";

struct Rig {
    models: Entity<ViewModels>,
    chat: Rc<common::Chat>,
    vcx: VisualTestContext,
}

fn sid() -> SessionId {
    SessionId::new(1).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

/// The window with people in two voice channels; the user is in Lounge.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let models = cx.update(|cx| {
        feat_chat::actions::bind_keys(cx);
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, sid(), 12, cx);
        fixtures::set_rooms(&m, sid(), 65, cx);
        fixtures::call(&m, sid(), Duration::ZERO, cx);
        m
    });
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat.clone(), None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    // A field loses the focus only in the active window.
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    Rig { models, chat, vcx }
}

impl Rig {
    fn shown(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn at(&mut self, name: &'static str) -> Point<Pixels> {
        self.vcx.debug_bounds(name).unwrap().center()
    }

    fn click(&mut self, name: &'static str) {
        let at = self.at(name);
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn clear(&mut self) {
        self.vcx.simulate_keystrokes("ctrl-a backspace");
    }

    /// Presses `from` and moves to `to`, without letting go.
    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let none = Modifiers::none();
        self.vcx.simulate_mouse_down(from, MouseButton::Left, none);
        for at in [from + point(px(8.), px(0.)), to] {
            self.vcx.simulate_mouse_move(at, MouseButton::Left, none);
            self.vcx.run_until_parked();
        }
    }

    fn release(&mut self, at: Point<Pixels>) {
        (self.vcx).simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn state(&mut self, state: &ConnectionState) {
        let servers = self.vcx.read_entity(&self.models, |m, _| m.servers.clone());
        self.vcx.update(|_, cx| {
            servers.update(cx, |s, cx| {
                s.set_state(sid(), state);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn asked(&self) -> Vec<CallAction> {
        self.chat.voice.take()
    }
}

fn status(text: &str) -> CallAction {
    CallAction::Status {
        channel: ch(10),
        status: text.into(),
    }
}

#[gpui::test]
fn rows_say_who_is_in_and_for_how_long(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    assert!(rig.shown("voice-room-timer"));
    assert!(rig.shown("channel-in-call"), "the call's channel is marked");
    assert!(rig.shown(LOUNGE_STATUS));
    assert!(rig.shown(GAMES_STATUS));

    // Everybody left: what the last session said goes with them.
    let m = rig.models.clone();
    (rig.vcx).update(|_, cx| fixtures::set_voice(&m, sid(), 10, &[], cx));
    rig.vcx.run_until_parked();
    assert!(!rig.shown("voice-room-timer"));
    assert!(!rig.shown(GAMES_STATUS));
}

#[gpui::test]
fn the_status_of_the_own_channel_can_be_written(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.click(GAMES_STATUS);
    assert!(!rig.shown(EDITOR), "only in the channel the user is in");

    rig.click(LOUNGE_STATUS);
    assert!(rig.shown(EDITOR));
    rig.clear();
    rig.vcx.simulate_input("  quiz   night ");
    rig.vcx.simulate_keystrokes("enter");
    assert_eq!(rig.asked(), [status("quiz night")]);
    assert!(!rig.shown(EDITOR));

    // The same text again sends nothing; an empty one clears the line.
    rig.click(LOUNGE_STATUS);
    rig.vcx.simulate_keystrokes("enter");
    assert!(rig.asked().is_empty());
    rig.click(LOUNGE_STATUS);
    rig.clear();
    rig.vcx.simulate_keystrokes("enter");
    assert_eq!(rig.asked(), [status("")]);
    assert!(rig.chat.sent.borrow().is_empty(), "no message was sent");
}

#[gpui::test]
fn leaving_the_field_keeps_the_status(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.click(LOUNGE_STATUS);
    rig.vcx.simulate_input("x");
    rig.vcx.simulate_keystrokes("escape");
    assert!(!rig.shown(EDITOR));

    rig.click(LOUNGE_STATUS);
    rig.vcx.simulate_input("x");
    rig.click("composer");
    assert!(!rig.shown(EDITOR), "a click elsewhere gives up too");

    // The connection drops while writing.
    rig.click(LOUNGE_STATUS);
    assert!(rig.shown(EDITOR));
    rig.state(&ConnectionState::ServerBusy);
    assert!(!rig.shown(EDITOR));
    rig.click(LOUNGE_STATUS);
    assert!(!rig.shown(EDITOR));
    assert!(rig.asked().is_empty());
}

#[gpui::test]
fn somebody_is_dragged_to_another_channel(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let (fox, games, lounge) = (rig.at("voice-person-2"), rig.at(GAMES), rig.at(LOUNGE));
    rig.drag(fox, games);
    assert!(rig.shown("voice-drag"));
    rig.release(games);
    let (user, to) = (UserId::new(2).unwrap(), ch(11));
    assert_eq!(rig.asked(), [CallAction::Move { user, to }]);
    assert!(
        rig.chat.joined.borrow().is_empty(),
        "the drop joins nothing"
    );

    // Back where they came from, and Escape on the way, move nobody.
    rig.drag(fox, lounge);
    rig.release(lounge);
    rig.drag(fox, games);
    rig.vcx.simulate_keystrokes("escape");
    assert!(!rig.shown("voice-drag"));
    (rig.vcx).simulate_mouse_move(games, MouseButton::Left, Modifiers::none());
    assert!(!rig.shown("voice-drag"), "until the next press");
    rig.release(games);
    assert!(rig.asked().is_empty());
    assert!(rig.chat.joined.borrow().is_empty());
}

#[gpui::test]
fn a_drag_is_checked_again_at_the_drop(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let (fox, games) = (rig.at("voice-person-2"), rig.at(GAMES));
    assert!(!rig.shown("voice-person-1"), "the user themselves stays");
    rig.drag(fox, games);
    let m = rig.models.clone();
    (rig.vcx).update(|_, cx| fixtures::set_voice(&m, sid(), 10, &[1, 3], cx));
    rig.vcx.run_until_parked();
    let games = rig.at(GAMES);
    rig.release(games);
    assert!(rig.asked().is_empty(), "they had left");
}

#[gpui::test]
fn a_person_is_moved_from_their_menu(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let at = rig.at("voice-person-2");
    (rig.vcx).simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    (rig.vcx).simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    rig.vcx.run_until_parked();
    assert!(rig.shown("volume-menu"));
    assert!(rig.shown("moderator-lines"));

    // The list of channels stands beside the menu, not in it: a press there
    // must not close the menu before the click lands.
    let row = rig.at("moderator-move");
    (rig.vcx).simulate_mouse_move(row, None, Modifiers::none());
    rig.vcx.run_until_parked();
    rig.click("moderator-to-12");
    let user = UserId::new(2).unwrap();
    assert_eq!(rig.asked(), [CallAction::Move { user, to: ch(12) }]);
    assert!(!rig.shown("volume-menu"));
}
