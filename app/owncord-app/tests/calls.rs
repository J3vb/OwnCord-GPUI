//! DM calls in the whole window: the card of a call that rings and its keys
//! (UI-62), and the panel of a DM's call (UI-63).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::rc::Rc;
use std::time::Duration;

use feat_chat::CallCard;
use gpui::{
    AppContext as _, Entity, KeyUpEvent, Keystroke, Modifiers, MouseButton, TestAppContext,
    VisualTestContext, px, size,
};
use owncord_app::voice::ring_keys;
use owncord_app::window::shell::AppShell;
use owncord_client::types::{
    AnsweredCall, CallStatus, CallsView, ChannelId, ConnectionState, DeltaGroup, DeltaKind,
    OutgoingCall, PeerTrust, Rev, RingPhase, SessionId, UserId,
};
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{SettingsTab, ViewModels, fixtures};

const DM: i64 = 100;

struct Rig {
    models: Entity<ViewModels>,
    chat: Rc<common::Chat>,
    vcx: VisualTestContext,
}

fn sid(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

/// The window on server 1, with one DM and one group.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let sent = Rc::clone(&chat);
    let models = cx.update(|cx| {
        feat_chat::actions::bind_keys(cx);
        let m = fixtures::models(cx);
        fixtures::load(&m, sid(1), 12, cx);
        let dms = vec![
            fixtures::dm(DM, "ann", 2, "hello"),
            fixtures::group(DM + 1, "Crew", Some(2), &[2, 3], "hi"),
        ];
        fixtures::set_dms(&m, sid(1), dms, cx);
        m
    });
    let mut registry = DestinationRegistry::new();
    let card = cx.update(|cx| {
        feat_chat::register(&mut registry, models.clone(), chat.clone(), None, cx);
        let card = cx.new(|cx| CallCard::new(models.clone(), chat, cx));
        ring_keys::start(card.clone(), models.clone(), cx).detach();
        card
    });
    let (m, registry) = (models.clone(), Rc::new(registry));
    let (_, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(m, registry, w, cx).with_notices(Rc::new([card.into()])))
        });
    vcx.run_until_parked();
    Rig {
        models,
        chat: sent,
        vcx,
    }
}

impl Rig {
    /// Lets the DM `dm` of server `session` ring for `seconds` more.
    fn ring(&mut self, session: u64, dm: i64, seconds: u64) {
        let until = self.vcx.executor().now() + Duration::from_secs(seconds);
        let m = self.models.clone();
        (self.vcx).update(|_, cx| {
            fixtures::set_ring(&m, sid(session), Some((dm, 2, until)), cx);
        });
        self.vcx.run_until_parked();
    }

    fn with(&mut self, f: impl FnOnce(&Entity<ViewModels>, &mut gpui::App)) {
        let m = self.models.clone();
        self.vcx.update(|_, cx| f(&m, cx));
        self.vcx.run_until_parked();
    }

    /// Shows the DM `dm` in the main pane.
    fn show(&mut self, dm: i64) {
        self.nav(|n| {
            n.open_channel(sid(1), ChannelId::new(dm).unwrap());
        });
    }

    /// The user is in the call of `dm` with `others`.
    fn in_call(&mut self, dm: i64, others: &[i64]) {
        let mut people = vec![1];
        people.extend(others);
        self.with(|m, cx| {
            fixtures::set_voice(m, sid(1), dm, &people, cx);
            fixtures::call_in(m, sid(1), dm, Duration::ZERO, cx);
        });
    }

    fn quiet(&mut self, session: u64) {
        let m = self.models.clone();
        (self.vcx).update(|_, cx| fixtures::set_ring(&m, sid(session), None, cx));
        self.vcx.run_until_parked();
    }

    fn state(&mut self, state: &ConnectionState) {
        let servers = self.vcx.read_entity(&self.models, |m, _| m.servers.clone());
        self.vcx.update(|_, cx| {
            servers.update(cx, |s, cx| {
                s.set_state(sid(1), state);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn nav(&mut self, f: impl FnOnce(&mut owncord_viewmodel::Navigator)) {
        let navigator = (self.vcx).read_entity(&self.models, |m, _| m.navigator.clone());
        self.vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                f(n);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn shown(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        let at = self.vcx.debug_bounds(name).unwrap().center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    /// Presses `key`, and lets it go unless it is `held`.
    fn key(&mut self, key: &'static str, held: bool) {
        self.vcx.simulate_keystrokes(key);
        if !held {
            let keystroke = Keystroke::parse(key).unwrap();
            self.vcx.simulate_event(KeyUpEvent { keystroke });
        }
    }

    fn answers(&self) -> Vec<(u64, i64, bool)> {
        self.chat.calls.borrow().clone()
    }

    fn open_dm(&mut self) -> Option<ChannelId> {
        (self.vcx).read_entity(&self.models, |m, cx| m.navigator.read(cx).open_dm())
    }
}

#[gpui::test]
fn a_ringing_call_shows_until_it_ends(cx: &mut TestAppContext) {
    let mut r = open(cx);
    assert!(!r.shown("call-card") && !r.shown("direct-button-ringing"));
    r.ring(1, DM, 30);
    assert!(r.shown("call-card") && r.shown("direct-button-ringing"));
    let (card, button) = (
        r.vcx.debug_bounds("call-card").unwrap(),
        r.vcx.debug_bounds("direct-button").unwrap(),
    );
    assert!(card.bottom() < button.top(), "in the corner above");
    assert!(
        card.right() > button.left(),
        "at the side of the Direct button"
    );
    r.click("call-card-accept");
    r.click("call-card-decline");
    assert_eq!(r.answers(), [(1, DM, true), (1, DM, false)]);
    r.quiet(1);
    assert!(!r.shown("call-card") && !r.shown("direct-button-ringing"));
}

/// UI-62: the card names the server once there are two to tell apart.
#[gpui::test]
fn the_card_names_the_server_when_there_are_more(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(1, DM, 30);
    assert!(r.shown("call-card") && !r.shown("call-server"));
    r.with(|m, cx| {
        let servers = m.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", sid(2));
            cx.notify();
        });
    });
    assert!(r.shown("call-server"));
    let (card, line) = (
        r.vcx.debug_bounds("call-card").unwrap(),
        r.vcx.debug_bounds("call-server").unwrap(),
    );
    let accept = r.vcx.debug_bounds("call-card-accept").unwrap();
    assert!(line.right() < card.right() && line.bottom() < accept.top());
}

/// Edge case: two servers ring at once. The newest call shows, and when it
/// ends the other one, also when its server is not on screen.
#[gpui::test]
fn the_newest_of_two_calls_shows_first(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(2, 500, 10);
    assert!(r.shown("call-card"));
    assert!(!r.shown("direct-button-ringing"), "another server's call");
    r.ring(1, DM + 1, 30);
    assert!(r.shown("call-card-keys"));
    r.key("escape", false);
    r.quiet(1);
    assert!(r.shown("call-card"));
    r.key("escape", false);
    assert_eq!(r.answers(), [(1, DM + 1, false), (2, 500, false)]);
}

/// Edge case: a newer call takes the card between the press and the release
/// of Accept: neither call is answered.
#[gpui::test]
fn a_click_answers_only_the_call_it_began_on(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(2, 500, 10);
    let at = r.vcx.debug_bounds("call-card-accept").unwrap().center();
    r.vcx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    r.ring(1, DM, 30);
    r.vcx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(r.answers(), []);
    r.click("call-card-accept");
    assert_eq!(r.answers(), [(1, DM, true)]);
}

/// Edge case: the newest call shows in its DM's panel; the older one of
/// another server still has a card.
#[gpui::test]
fn the_card_shows_the_call_that_no_panel_does(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.ring(2, 500, 10);
    r.ring(1, DM, 30);
    assert!(r.shown("call-panel") && r.shown("call-card"));
    assert!(!r.shown("call-card-keys"), "they answer the newest call");
    r.click("call-card-decline");
    r.click("call-accept");
    assert_eq!(r.answers(), [(2, 500, false), (1, DM, true)]);
}

/// Edge case: the socket is down. Nothing is sent and the call goes on
/// ringing, so it can be picked up once the server is back.
#[gpui::test]
fn a_call_waits_while_the_server_is_away(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(1, DM, 30);
    r.state(&ConnectionState::ServerBusy);
    r.click("call-card-accept");
    r.key("ctrl-enter", false);
    assert_eq!(r.answers(), []);
    assert!(r.shown("call-card"));
    r.state(&ConnectionState::Connected {
        restart_at: None,
        attempt: owncord_client::types::AttemptId(2),
    });
    r.key("ctrl-enter", false);
    assert_eq!(r.answers(), [(1, DM, true)]);
}

#[gpui::test]
fn a_held_accept_does_not_send_the_draft(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.vcx.simulate_input("draft");
    r.ring(1, DM, 30);
    r.key("ctrl-enter", true);
    r.quiet(1);
    r.key("ctrl-enter", true);
    r.key("ctrl-enter", false);
    assert_eq!(r.answers(), [(1, DM, true)]);
    assert!(r.chat.sent.borrow().is_empty());
    // The key is the composer's again.
    r.key("ctrl-enter", false);
    assert_eq!(*r.chat.sent.borrow(), ["draft"]);
}

#[gpui::test]
fn escape_closes_what_is_open_before_it_declines(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM).unwrap());
    });
    r.ring(1, DM + 1, 30);
    let (card, popup) = (
        r.vcx.debug_bounds("call-card").unwrap(),
        r.vcx.debug_bounds("dm-popup").unwrap(),
    );
    assert!(card.top() < popup.top() && card.right() > popup.left());
    r.key("escape", true);
    assert_eq!(r.open_dm(), None, "the popup closed");
    r.key("escape", false);
    assert_eq!(r.answers(), [], "the same press, held");
    r.key("escape", false);
    assert_eq!(r.answers(), [(1, DM + 1, false)]);
}

/// A click on the card is not a click away from the popup under it.
#[gpui::test]
fn answering_leaves_the_popup_open(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM).unwrap());
    });
    r.ring(1, DM + 1, 30);
    r.click("call-card-decline");
    assert_eq!(r.answers(), [(1, DM + 1, false)]);
    assert!(r.open_dm().is_some());
}

#[gpui::test]
fn the_keys_rest_under_the_settings(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(1, DM, 30);
    r.nav(|n| {
        n.open_settings(SettingsTab::Account);
    });
    r.key("ctrl-enter", false);
    r.key("escape", false);
    assert_eq!(r.answers(), []);
    assert!(r.shown("call-card"), "the card shows over the settings");
}

/// A ring in the DM on screen is answered in its panel, not on a card too.
#[gpui::test]
fn the_dm_on_screen_answers_in_its_panel(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    assert!(!r.shown("call-panel"));
    r.ring(1, DM, 30);
    assert!(r.shown("call-panel") && !r.shown("call-card"));
    r.click("call-accept");
    r.click("call-decline");
    r.key("escape", false);
    let (accept, decline) = ((1, DM, true), (1, DM, false));
    assert_eq!(r.answers(), [accept, decline, decline]);
    r.nav(|n| {
        n.open_settings(SettingsTab::Account);
    });
    assert!(r.shown("call-card"), "the settings cover the panel");
    r.nav(|n| {
        n.close_settings();
    });
    assert!(!r.shown("call-card"));
    r.nav(|n| {
        n.toggle_moderation();
    });
    assert!(r.shown("call-card"), "so does the Moderation centre");
}

#[gpui::test]
fn the_popup_answers_in_one_row(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM).unwrap());
    });
    r.ring(1, DM, 30);
    assert!(r.shown("call-row") && !r.shown("call-card"));
    r.click("call-accept");
    assert_eq!(r.answers(), [(1, DM, true)]);
    let covers = |r: &mut Rig, on| {
        r.with(|m, cx| {
            let grid = m.read(cx).call_grid.clone();
            grid.update(cx, |g, cx| {
                assert!(g.set_covers(on));
                cx.notify();
            });
        });
    };
    covers(&mut r, true);
    assert!(r.shown("call-card"), "a tile lies over the popup");
    covers(&mut r, false);
    assert!(!r.shown("call-card"));
}

#[gpui::test]
fn the_call_button_calls_or_joins(cx: &mut TestAppContext) {
    let mut r = open(cx);
    assert!(!r.shown("main-call"), "a channel has none");
    r.show(DM);
    r.click("main-call");
    assert_eq!(*r.chat.rings.borrow(), [(DM, true)]);
    r.with(|m, cx| fixtures::set_voice(m, sid(1), DM, &[2], cx));
    assert!(r.shown("call-row"), "somebody waits there");
    r.click("main-call");
    r.click("call-join");
    assert_eq!(r.answers(), [(1, DM, true), (1, DM, true)]);
    r.in_call(DM, &[2]);
    r.click("main-call");
    assert_eq!(r.chat.rings.borrow().len() + r.answers().len(), 3);
}

#[gpui::test]
fn the_panel_shows_whose_key_was_checked(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.in_call(DM, &[2]);
    assert!(!r.shown("shield-2"), "not checked yet");
    let peers = [(2, PeerTrust::Blocked, Some("NEW"))];
    r.with(|m, cx| fixtures::identities(m, &peers, cx));
    assert!(r.shown("shield-1"), "the user's own number");
    r.click("shield-2");
    assert!(r.shown("identity-warning"));
}

/// Edge case: nobody picks up. The user stays in the call, and can ring
/// again or leave.
#[gpui::test]
fn an_unanswered_call_can_ring_again(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.in_call(DM, &[]);
    let until = r.vcx.executor().now() + Duration::from_secs(30);
    let calls = |phase| CallsView {
        outgoing: Some(OutgoingCall {
            channel: ChannelId::new(DM).unwrap(),
            phase,
            pending: [UserId::new(2).unwrap()].into(),
        }),
        ..CallsView::default()
    };
    r.with(|m, cx| fixtures::set_calls(m, sid(1), calls(RingPhase::Ringing { until }), cx));
    assert!(r.shown("call-face-1") && r.shown("call-face-2"));
    assert!(!r.shown("call-ring-again"));
    r.with(|m, cx| fixtures::set_calls(m, sid(1), calls(RingPhase::NoAnswer), cx));
    assert!(!r.shown("call-face-2"), "they never came");
    r.click("call-ring-again");
    assert_eq!(*r.chat.rings.borrow(), [(DM, false)]);
    r.click("call-leave");
    assert_eq!(r.chat.left.get(), 1);
}

#[gpui::test]
fn a_call_that_never_went_out_can_ring_again(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.in_call(DM, &[]);
    assert!(!r.shown("call-caption"));
    r.with(|m, cx| {
        let calls = m.read(cx).calls.clone();
        calls.update(cx, |c, cx| {
            c.set_failed(sid(1), ChannelId::new(DM).unwrap());
            cx.notify();
        });
    });
    assert!(r.shown("call-caption"));
    r.click("call-ring-again");
    assert_eq!(*r.chat.rings.borrow(), [(DM, false)]);
}

/// Edge cases: the group is not the one on screen, its call ends before or
/// after the group goes, and the user leaves the group themselves.
#[gpui::test]
fn a_call_that_ends_with_its_group_says_so(cx: &mut TestAppContext) {
    const GROUP: i64 = DM + 1;
    let mut r = open(cx);
    let group = ChannelId::new(GROUP).unwrap();
    let mut taken_out = |ended_first: bool, by_user: bool, open: i64| {
        r.with(|m, cx| {
            let dms = vec![
                fixtures::dm(DM, "ann", 2, "hello"),
                fixtures::group(GROUP, "Crew", Some(2), &[2, 3], "hi"),
            ];
            fixtures::set_dms(m, sid(1), dms, cx);
        });
        r.show(open);
        r.in_call(GROUP, &[2]);
        if by_user {
            r.nav(|n| n.begin_closing(sid(1), group));
        }
        let end = |r: &mut Rig| {
            r.with(|m, cx| {
                let now = std::time::Instant::now();
                m.update(cx, |m, cx| m.set_call_status(CallStatus::Idle, now, cx));
            });
        };
        if ended_first {
            end(&mut r);
        }
        r.with(|m, cx| {
            let gone = vec![DeltaKind::ChannelRemoved { channel: group }];
            let gone = DeltaGroup::new(sid(1), Rev(200), gone);
            m.update(cx, |m, cx| m.apply_group(gone, cx));
        });
        end(&mut r);
        r.vcx.update(|_, cx| {
            let said = owncord_ui::toast::shown(cx).into_iter();
            let said: Vec<_> = said.map(|t| (t.message, t.count)).collect();
            owncord_ui::toast::clear(cx);
            said
        })
    };
    let text = [("You're no longer in this group conversation".to_owned(), 1)];
    assert_eq!(taken_out(true, false, DM), text);
    assert_eq!(taken_out(false, false, DM), text);
    assert_eq!(taken_out(false, false, GROUP), text, "on screen: once");
    assert!(taken_out(true, true, DM).is_empty(), "they left it");
}

#[gpui::test]
fn the_panel_counts_folds_and_resizes(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    let since = r.vcx.executor().now();
    r.in_call(DM, &[2]);
    let answered = CallsView {
        answered: Some(AnsweredCall {
            channel: ChannelId::new(DM).unwrap(),
            since,
            alone: false,
        }),
        ..CallsView::default()
    };
    r.with(|m, cx| fixtures::set_calls(m, sid(1), answered, cx));
    assert!(r.shown("call-timer") && r.shown("call-secured"));
    let height = |r: &mut Rig| f32::from(r.vcx.debug_bounds("call-panel").unwrap().size.height);
    let before = height(&mut r);
    let grip = r.vcx.debug_bounds("call-resize").unwrap().center();
    let none = Modifiers::none();
    r.vcx.simulate_mouse_down(grip, MouseButton::Left, none);
    let up = gpui::point(grip.x, grip.y - px(60.));
    r.vcx.simulate_mouse_move(up, MouseButton::Left, none);
    r.vcx.simulate_mouse_up(up, MouseButton::Left, none);
    assert!((height(&mut r) - before + 60.).abs() < 1.);
    r.vcx.simulate_mouse_move(grip, None, none);
    assert!((height(&mut r) - before + 60.).abs() < 1., "the drag ended");
    r.click("call-fold");
    assert!(r.shown("call-row") && !r.shown("call-stage"));
    r.click("call-mute");
    assert!(r.shown("call-row"), "the buttons work folded too");
    r.click("call-fold");
    assert!(
        (height(&mut r) - before + 60.).abs() < 1.,
        "the height stays"
    );
}

/// Edge case: a short window. The panel folds by itself, so the chat keeps
/// its room.
#[gpui::test]
fn a_short_window_shows_the_row(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.in_call(DM, &[2]);
    assert!(r.shown("call-stage"));
    r.vcx.simulate_resize(size(px(1280.), px(420.)));
    r.vcx.run_until_parked();
    assert!(r.shown("call-row") && !r.shown("call-fold"));
}

/// The user is the first of a call, also when they were called.
#[gpui::test]
fn the_user_is_the_first_in_the_panel(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM);
    r.in_call(DM, &[2]);
    let mut at = |name| r.vcx.debug_bounds(name).unwrap();
    assert!(at("call-face-1").right() < at("call-face-2").left());
}

/// The card shows the last message from before the call: the call writes one
/// of its own.
#[gpui::test]
fn the_card_keeps_the_message_from_before_the_call(cx: &mut TestAppContext) {
    let mut r = open(cx);
    let write = |r: &mut Rig, text: &str| {
        let dms = vec![fixtures::dm(DM, "ann", 2, text)];
        r.with(|m, cx| fixtures::set_dms(m, sid(1), dms, cx));
    };
    let width = |r: &mut Rig| r.vcx.debug_bounds("call-card-last").unwrap().size.width;
    r.ring(1, DM, 20);
    let before = width(&mut r);
    write(&mut r, "started a call");
    assert_eq!(width(&mut r), before);
    r.quiet(1);
    r.ring(1, DM, 30);
    assert!(width(&mut r) > before, "another ring reads it again");
}

/// More people than the panel has room for: the first ones are on top and
/// the rest is a scroll away.
#[gpui::test]
fn many_people_in_the_panel_scroll(cx: &mut TestAppContext) {
    let mut r = open(cx);
    let others: Vec<i64> = (2..=40).collect();
    r.with(|m, cx| {
        let dms = vec![fixtures::group(DM + 2, "Many", Some(2), &others, "hi")];
        fixtures::set_dms(m, sid(1), dms, cx);
    });
    r.show(DM + 2);
    r.in_call(DM + 2, &others);
    assert!(r.shown("call-stage"));
    let mut at = |name| r.vcx.debug_bounds(name).unwrap();
    let (stage, first) = (at("call-stage"), at("call-face-1"));
    assert!(first.top() >= stage.top(), "{first:?} in {stage:?}");
    assert!(at("call-face-40").top() > stage.bottom());
    r.vcx.simulate_event(gpui::ScrollEvent {
        position: stage.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-5000.))),
        ..Default::default()
    });
    r.vcx.run_until_parked();
    let last = r.vcx.debug_bounds("call-face-40").unwrap();
    assert!(last.bottom() <= stage.bottom(), "{last:?} in {stage:?}");
}

/// The popup's one row has room for its words and every button, also with
/// "Ring again".
#[gpui::test]
fn the_popup_fits_ring_again(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM + 1).unwrap());
    });
    r.in_call(DM + 1, &[2]);
    assert!(!r.shown("call-ring-again"), "somebody came");
    r.in_call(DM + 1, &[]);
    let unanswered = CallsView {
        outgoing: Some(OutgoingCall {
            channel: ChannelId::new(DM + 1).unwrap(),
            phase: RingPhase::NoAnswer,
            pending: [UserId::new(2).unwrap()].into(),
        }),
        ..CallsView::default()
    };
    r.with(|m, cx| fixtures::set_calls(m, sid(1), unanswered, cx));
    let mut at = |name| r.vcx.debug_bounds(name).unwrap();
    let (row, title) = (at("call-row"), at("call-row-title"));
    assert!(title.size.width >= px(60.), "{title:?} in {row:?}");
    assert!(at("call-leave").right() <= row.right());
    r.click("call-ring-again");
    assert_eq!(*r.chat.rings.borrow(), [(DM + 1, false)]);
}

/// Nor does it move when somebody starts or stops to speak.
#[gpui::test]
fn a_speaker_does_not_move_the_row(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM).unwrap());
    });
    r.in_call(DM, &[2]);
    let quiet = r.vcx.debug_bounds("call-row").unwrap();
    let title = r.vcx.debug_bounds("call-row-title").unwrap();
    r.with(|m, cx| {
        let mut status = m.read(cx).voice.read(cx).status().clone();
        if let CallStatus::Held { media, .. } = &mut status {
            media.speaking = [UserId::new(2).unwrap()].into();
        }
        let now = std::time::Instant::now();
        m.update(cx, |m, cx| m.set_call_status(status, now, cx));
    });
    let above = r.vcx.debug_bounds("call-row-title").unwrap();
    assert!(above.top() < title.top(), "a second line: {above:?}");
    assert_eq!(r.vcx.debug_bounds("call-row"), Some(quiet));
}

/// A group's popup shows one face beside why nobody came, so that the words
/// fit.
#[gpui::test]
fn the_popup_has_room_for_why_nobody_came(cx: &mut TestAppContext) {
    let mut r = open(cx);
    let group = ChannelId::new(DM + 1).unwrap();
    r.nav(|n| {
        n.open_dm_popup(group);
    });
    r.in_call(DM + 1, &[]);
    let until = r.vcx.executor().now() + Duration::from_secs(30);
    for phase in [RingPhase::Ringing { until }, RingPhase::Declined] {
        let calls = CallsView {
            outgoing: Some(OutgoingCall {
                channel: group,
                phase,
                pending: [UserId::new(2).unwrap(), UserId::new(3).unwrap()].into(),
            }),
            ..CallsView::default()
        };
        r.with(|m, cx| fixtures::set_calls(m, sid(1), calls, cx));
        let title = r.vcx.debug_bounds("call-row-title").unwrap();
        let words = r.vcx.debug_bounds("call-row-words").unwrap();
        assert!(words.size.width >= px(120.), "{words:?}");
        assert!(title.right() < words.right(), "{title:?} in {words:?}");
        assert!(!r.shown("call-face-3"));
    }
}

/// The members of a group who are not in the call show too, and can be rung.
#[gpui::test]
fn a_group_shows_who_is_missing(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.show(DM + 1);
    r.in_call(DM + 1, &[2]);
    assert!(r.shown("call-face-2") && r.shown("call-face-3"));
    r.click("call-ring-again");
    assert_eq!(*r.chat.rings.borrow(), [(DM + 1, false)]);
    r.in_call(DM + 1, &[2, 3]);
    assert!(!r.shown("call-ring-again"));
}

/// UI-62, UI-63: the card and the panel pick up with the camera on too; the
/// one row has no room for that.
#[gpui::test]
fn a_call_is_answered_with_video(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(1, DM, 30);
    r.click("call-card-video");
    r.show(DM);
    r.click("call-accept-video");
    assert_eq!(*r.chat.videos.borrow(), [(DM, false), (DM, false)]);
    r.show(1);
    r.nav(|n| {
        n.open_dm_popup(ChannelId::new(DM).unwrap());
    });
    assert!(r.shown("call-accept") && !r.shown("call-accept-video"));
}

#[gpui::test]
fn an_answer_while_the_server_is_away_says_why_nothing_happens(cx: &mut TestAppContext) {
    let mut r = open(cx);
    r.ring(1, DM, 30);
    r.state(&ConnectionState::ServerBusy);
    r.click("call-card-accept");
    r.click("call-card-video");
    let said = r.vcx.update(|_, cx| owncord_ui::toast::shown(cx));
    let said: Vec<_> = said.into_iter().map(|t| (t.message, t.count)).collect();
    assert_eq!(said, [("Can't answer while reconnecting".to_owned(), 2)]);
    assert_eq!(r.answers(), []);
    assert!(r.chat.videos.borrow().is_empty());
}
