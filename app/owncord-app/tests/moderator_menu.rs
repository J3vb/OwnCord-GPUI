//! What a moderator can do to somebody in voice from that person's own menu:
//! the same acts as in the volume menu, only while they can be done.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;

use gpui::{AppContext as _, Entity, TestAppContext, VisualTestContext, px, size};
use owncord_app::shell::AppShell;
use owncord_client::types::{
    CallAction, ChannelId, ConnectionState, DeltaGroup, DeltaKind, Rev, SessionId, UserId,
};
use owncord_services::{Person, people_chat};
use owncord_ui::{DestinationRegistry, MenuItem};
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};

const LOUNGE: i64 = 10;
const FOX: i64 = 2;

struct Rig {
    models: Entity<ViewModels>,
    chat: Rc<common::Chat>,
    vcx: VisualTestContext,
}

fn sid() -> SessionId {
    SessionId::new(1).unwrap()
}

fn user(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

/// The window with people in two voice channels, where the user moderates.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, sid(), 12, cx);
        fixtures::set_rooms(&m, sid(), 65, cx);
        m
    });
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat.clone(), None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    Rig { models, chat, vcx }
}

impl Rig {
    /// The entries for user `n` of the server `on`.
    fn items_on(&mut self, on: SessionId, n: i64) -> Vec<MenuItem> {
        let person = Person {
            session: on,
            user: user(n),
        };
        self.vcx
            .update(|_, cx| people_chat(cx).unwrap().voice_items(person, cx))
    }

    fn items(&mut self, n: i64) -> Vec<MenuItem> {
        self.items_on(sid(), n)
    }

    fn pick(&mut self, items: &[MenuItem], label: &str) {
        let item = items.iter().find(|i| i.label() == label).unwrap();
        self.vcx.update(|window, cx| item.activate(window, cx));
        self.vcx.run_until_parked();
    }

    fn in_lounge(&mut self, people: &[i64]) {
        let m = self.models.clone();
        self.vcx
            .update(|_, cx| fixtures::set_voice(&m, sid(), LOUNGE, people, cx));
        self.vcx.run_until_parked();
    }

    fn cut_off(&mut self) {
        let servers = self.vcx.read_entity(&self.models, |m, _| m.servers.clone());
        self.vcx.update(|_, cx| {
            servers.update(cx, |s, cx| {
                s.set_state(sid(), &ConnectionState::ServerBusy);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }
}

fn labels(items: &[MenuItem]) -> Vec<&str> {
    items.iter().map(MenuItem::label).collect()
}

#[gpui::test]
fn a_person_in_voice_is_moderated_from_their_menu(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let items = rig.items(FOX);
    let all = ["Server mute", "Server deafen", "Disconnect"];
    assert_eq!(labels(&items), all);
    for label in all {
        rig.pick(&items, label);
    }
    let (channel, user) = (ChannelId::new(LOUNGE).unwrap(), user(FOX));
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
    assert!(rig.items(1).is_empty(), "the user, who is in Lounge too");
    assert!(rig.items(4).is_empty(), "in no voice channel");
    let elsewhere = SessionId::new(9).unwrap();
    assert!(rig.items_on(elsewhere, FOX).is_empty());

    // Without the right to moderate there.
    let channels = fixtures::channels();
    let group = DeltaGroup::new(
        sid(),
        Rev(200),
        vec![DeltaKind::ChannelTreeChanged { channels }],
    );
    let models = rig.models.clone();
    rig.vcx
        .update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    assert!(rig.items(FOX).is_empty());
}

/// Edge case: the menu stands open while they leave voice, or while the
/// connection goes.
#[gpui::test]
fn an_open_menu_does_nothing_to_who_left(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let items = rig.items(FOX);
    rig.in_lounge(&[1, 3]);
    rig.pick(&items, "Disconnect");
    assert!(rig.chat.voice.borrow().is_empty(), "they left");

    rig.in_lounge(&[1, FOX]);
    let items = rig.items(FOX);
    rig.cut_off();
    rig.pick(&items, "Server mute");
    assert!(rig.chat.voice.borrow().is_empty(), "no connection");
    let grey = rig.items(FOX);
    assert_eq!(grey.len(), 3);
    for item in &grey {
        assert!(!item.is_enabled(), "{}", item.label());
        assert!(item.detail_text().unwrap().contains("not connected"));
    }
}
