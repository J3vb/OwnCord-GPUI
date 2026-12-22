//! The moderator's lines in a person's menu (UI-64).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::Cell;
use std::rc::Rc;

use feat_chat::views::moderator_lines::ModeratorLines;
use gpui::{
    AppContext as _, DismissEvent, Entity, IntoElement, Modifiers, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div, px, size,
};
use owncord_client::types::{CallAction, ChannelId, ConnectionState, SessionId, UserId};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

/// The menu the lines stand in.
struct Menu(Entity<ModeratorLines>);

impl Render for Menu {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .child(div().w(px(260.)).child(self.0.clone()))
    }
}

struct Rig {
    models: Entity<ViewModels>,
    lines: Entity<ModeratorLines>,
    chat: Rc<common::Chat>,
    closed: Rc<Cell<u32>>,
    vcx: VisualTestContext,
}

fn sid() -> SessionId {
    SessionId::new(1).unwrap()
}

fn fox() -> UserId {
    UserId::new(2).unwrap()
}

/// The lines for fox, who is in Lounge.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let closed = Rc::new(Cell::new(0));
    let (models, lines) = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, sid(), 1, cx);
        fixtures::set_rooms(&m, sid(), 5, cx);
        let lines = cx.new(|cx| ModeratorLines::new(m.clone(), chat.clone(), sid(), fox(), cx));
        let n = Rc::clone(&closed);
        cx.subscribe(&lines, move |_, _: &DismissEvent, _| n.set(n.get() + 1))
            .detach();
        (m, lines)
    });
    let menu = lines.clone();
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(800.), px(600.)), move |_, cx| {
            cx.new(|_| Menu(menu))
        });
    vcx.run_until_parked();
    Rig {
        models,
        lines,
        chat,
        closed,
        vcx,
    }
}

impl Rig {
    fn shown(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        let at = self.vcx.debug_bounds(name).unwrap().center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn hover(&mut self, name: &'static str) {
        let at = self.vcx.debug_bounds(name).unwrap().center();
        self.vcx.simulate_mouse_move(at, None, Modifiers::none());
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn each_line_asks_the_server_and_closes_the_menu(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let (channel, user) = (ChannelId::new(10).unwrap(), fox());
    rig.click("moderator-mute");
    rig.click("moderator-deafen");
    rig.click("moderator-disconnect");
    assert_eq!(
        rig.chat.voice.take(),
        [
            CallAction::Mute {
                channel,
                user,
                muted: true
            },
            CallAction::Deafen {
                channel,
                user,
                deafened: true
            },
            CallAction::Disconnect { user },
        ]
    );
    assert_eq!(rig.closed.get(), 3);
}

#[gpui::test]
fn move_to_lists_the_other_channels(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    assert!(!rig.shown("moderator-channels"));
    rig.hover("moderator-move");
    assert!(rig.shown("moderator-channels"));
    assert!(!rig.shown("moderator-to-10"), "not where they are");
    let at = rig.vcx.debug_bounds("moderator-to-12").unwrap().center();
    assert!(rig.vcx.read_entity(&rig.lines, |l, _| l.covers(at)));

    // The pointer crosses to the list, and back over another line.
    rig.hover("moderator-to-12");
    assert!(rig.shown("moderator-channels"));
    rig.hover("moderator-mute");
    assert!(!rig.shown("moderator-channels"));

    rig.hover("moderator-move");
    rig.click("moderator-to-12");
    let to = ChannelId::new(12).unwrap();
    assert_eq!(
        rig.chat.voice.take(),
        [CallAction::Move { user: fox(), to }]
    );
    assert_eq!(rig.closed.get(), 1);
}

#[gpui::test]
fn the_lines_rest_without_a_connection_and_go_with_the_person(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.hover("moderator-move");
    let servers = (rig.vcx).read_entity(&rig.models, |m, _| m.servers.clone());
    rig.vcx.update(|_, cx| {
        servers.update(cx, |s, cx| {
            s.set_state(sid(), &ConnectionState::ServerBusy);
            cx.notify();
        });
    });
    rig.vcx.run_until_parked();
    assert!(rig.shown("moderator-away"));
    assert!(!rig.shown("moderator-channels"));
    rig.click("moderator-mute");
    rig.click("moderator-move");
    assert!(!rig.shown("moderator-channels"));
    assert!(rig.chat.voice.borrow().is_empty());
    assert_eq!(rig.closed.get(), 0, "the menu stays");

    // They leave voice while the menu is open.
    let m = rig.models.clone();
    (rig.vcx).update(|_, cx| fixtures::set_voice(&m, sid(), 10, &[1], cx));
    rig.vcx.run_until_parked();
    assert!(!rig.shown("moderator-lines"));
}
