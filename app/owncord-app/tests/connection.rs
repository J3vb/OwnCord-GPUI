//! The connection of a call in the whole window: the card over the voice
//! panel and the Room Info block (UI-66).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size,
};
use owncord_app::window::shell::AppShell;
use owncord_client::types::{CallStatus, SessionId, VoiceQuality};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{CallQuality, StreamKind, ViewModels, fixtures};

const CARD: &str = "connection-card";

struct Rig {
    models: Entity<ViewModels>,
    vcx: VisualTestContext,
}

/// The window during a call in Lounge that measured nothing yet.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let models = cx.update(|cx| {
        feat_chat::actions::bind_keys(cx);
        let session = SessionId::new(1).unwrap();
        let m = fixtures::models(cx);
        fixtures::load(&m, session, 12, cx);
        fixtures::call(&m, session, Duration::from_secs(5), cx);
        m
    });
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| feat_chat::register(&mut registry, models.clone(), chat, None, cx));
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx))
        });
    vcx.run_until_parked();
    Rig { models, vcx }
}

impl Rig {
    fn at(&mut self, name: &'static str) -> Option<Bounds<Pixels>> {
        self.vcx.debug_bounds(name)
    }

    fn click(&mut self, name: &'static str) {
        let at = self.at(name).unwrap().center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn measure(&mut self, pings: &[u32]) {
        let m = self.models.clone();
        self.vcx.update(|_, cx| fixtures::measure(&m, pings, cx));
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_click_on_the_ping_opens_and_closes_the_card(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    assert!(rig.at("voice-ping").is_some(), "also before a measurement");
    rig.measure(&[24]);
    assert!(rig.at(CARD).is_none());

    rig.click("voice-ping");
    let (card, panel) = (rig.at(CARD).unwrap(), rig.at("voice-panel").unwrap());
    assert!(card.bottom() < panel.top(), "{card:?} over {panel:?}");
    assert!(card.left() >= px(8.) && card.top() >= px(8.), "{card:?}");
    let over = rig.at("voice-ping").unwrap().center().x;
    assert!((card.center().x - over).abs() < px(1.) || card.left() == px(8.));
    assert!(rig.at("connection-quality").is_some());
    rig.measure(&[24, 90, 30]);
    assert!(rig.at(CARD).is_some());

    // A press in the card keeps it; the ping, Escape and a press elsewhere
    // close it.
    rig.click("connection-up");
    assert!(rig.at(CARD).is_some());
    rig.click("voice-ping");
    assert!(rig.at(CARD).is_none());
    rig.click("voice-ping");
    rig.vcx.simulate_keystrokes("escape");
    assert!(rig.at(CARD).is_none());
    rig.click("voice-ping");
    rig.click("member-rows");
    assert!(rig.at(CARD).is_none());
}

#[gpui::test]
fn the_card_goes_with_the_call(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.measure(&[24]);
    rig.click("voice-ping");
    let models = rig.models.clone();
    rig.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, Instant::now(), cx);
        });
    });
    rig.vcx.run_until_parked();
    assert!(rig.at(CARD).is_none());

    // The next call starts without it.
    rig.vcx.update(|_, cx| {
        let session = SessionId::new(1).unwrap();
        fixtures::call(&models, session, Duration::ZERO, cx);
    });
    rig.measure(&[30]);
    assert!(rig.at("voice-ping").is_some());
    assert!(rig.at(CARD).is_none());
}

#[gpui::test]
fn room_info_stands_under_the_member_list_during_a_call(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let (session, models) = (SessionId::new(1).unwrap(), rig.models.clone());
    (rig.vcx).update(|_, cx| fixtures::set_rooms(&models, session, 5, cx));
    rig.vcx.run_until_parked();
    let info = |rig: &mut Rig| {
        let models = rig.models.clone();
        rig.vcx.update(|_, cx| models.read(cx).room_info(cx))
    };
    let now = info(&mut rig).unwrap();
    assert_eq!((&*now.name, now.people, now.limit), ("Lounge", 3, 5));
    assert_eq!((now.sound, now.quality), (None, None));
    assert_eq!(now.streams, [(StreamKind::Screen, Some("fox".into()))]);
    rig.measure(&[24, 30]);
    let now = info(&mut rig).unwrap();
    assert_eq!(now.sound, Some((128, VoiceQuality::High)));
    assert_eq!(
        (now.quality, now.ping_ms),
        (Some(CallQuality::Good), Some(30))
    );

    let (list, block) = (rig.at("member-rows").unwrap(), rig.at("room-info").unwrap());
    assert!(list.bottom() <= block.top(), "{list:?} over {block:?}");
    assert!(rig.at("room-info-streams").is_some());

    // A short window has room for one line.
    rig.vcx.simulate_resize(size(px(1280.), px(600.)));
    rig.vcx.run_until_parked();
    assert!(rig.at("room-info-line").is_some());
    assert!(rig.at("room-info-streams").is_none());

    // It goes with the call.
    rig.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, Instant::now(), cx);
        });
    });
    rig.vcx.run_until_parked();
    assert!(rig.at("room-info").is_none());
}
