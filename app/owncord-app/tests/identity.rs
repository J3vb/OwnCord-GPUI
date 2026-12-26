//! The identity check in the whole window (UI-67): the shields of a call,
//! the keys trusted for somebody, and the warning about a new key there is
//! no room for.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

#[path = "common/chat_window.rs"]
mod chat_window;
mod common;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};
use owncord_app::voice::notices::show;
use owncord_client::types::{
    KeyChange, PeerSecurity, PeerTrust, SessionId, TrustedKey, UserId, VoiceNotice,
};
use owncord_ui::ToastKind;
use owncord_ui::toast::shown;
use owncord_viewmodel::PanelPhase;
use owncord_viewmodel::{ViewModels, fixtures};

const KEYS: &str = "trusted-keys";
const WARNING: &str = "identity-warning";

struct Rig {
    models: Entity<ViewModels>,
    chat: Rc<common::Chat>,
    vcx: VisualTestContext,
}

fn key(number: &str, confirmed: bool) -> TrustedKey {
    TrustedKey {
        key: Arc::from(number),
        safety_number: Arc::from(number),
        confirmed,
    }
}

/// The window during a call in Lounge with 2 and 3.
fn open(cx: &mut TestAppContext) -> Rig {
    owncord_ui::testing::init(cx);
    let chat = Rc::new(common::Chat::default());
    let models = cx.update(|cx| {
        feat_chat::actions::bind_keys(cx);
        let session = SessionId::new(1).unwrap();
        let m = fixtures::models(cx);
        fixtures::load(&m, session, 12, cx);
        fixtures::set_rooms(&m, session, 60, cx);
        fixtures::call(&m, session, Duration::from_secs(5), cx);
        m
    });
    let vcx = chat_window::open(&models, chat.clone(), cx);
    Rig { models, chat, vcx }
}

impl Rig {
    fn has(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn click(&mut self, name: &'static str) {
        let at = self.vcx.debug_bounds(name).expect(name).center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.vcx.run_until_parked();
    }

    fn peers(&mut self, peers: &[(i64, PeerTrust, Option<&str>)]) {
        let m = self.models.clone();
        self.vcx.update(|_, cx| fixtures::identities(&m, peers, cx));
        self.vcx.run_until_parked();
    }

    fn trusts(&self, keys: &[TrustedKey]) {
        *self.chat.keys.borrow_mut() = Some(keys.to_vec());
    }

    fn asks(&self) -> Vec<(String, bool)> {
        self.chat.key_asks.borrow().clone()
    }

    /// Whose key is blocked, and new, in the Room Info block.
    fn counted(&mut self) -> (usize, usize) {
        let m = self.models.clone();
        self.vcx.update(|_, cx| {
            let info = m.read(cx).room_info(cx).unwrap();
            (info.blocked, info.new_keys)
        })
    }
}

#[gpui::test]
fn shields_follow_the_checked_keys(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    assert!(!rig.has("shield-2"), "nothing checked yet");
    rig.peers(&[(2, PeerTrust::Verified, Some("AA"))]);
    assert!(rig.has("shield-2") && !rig.has("shield-3"));
    assert!(rig.has("shield-1"), "the user's own number");
    assert!(!rig.has("shield-5"), "not in the user's channel");
    assert_eq!(rig.counted(), (0, 0));
    rig.peers(&[
        (2, PeerTrust::NewDevice, Some("AB")),
        (3, PeerTrust::Unverified, None),
    ]);
    assert_eq!(rig.counted(), (1, 1));

    // Nothing to trust: nothing opens.
    rig.click("shield-3");
    rig.click("shield-1");
    assert!(!rig.has(KEYS) && !rig.has(WARNING));
}

#[gpui::test]
fn the_new_key_is_confirmed_and_an_old_one_forgotten(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.trusts(&[key("NEW", false), key("OLD", true)]);
    rig.peers(&[(2, PeerTrust::NewDevice, Some("NEW"))]);
    rig.click("shield-2");
    assert!(rig.has(KEYS));
    rig.click("trusted-key-button-0");
    assert_eq!(rig.asks(), [("NEW".to_owned(), true)]);
    assert!(rig.has(KEYS));
    assert!(
        !rig.has("trusted-key-button-0"),
        "confirmed, and in the call"
    );
    rig.click("trusted-key-button-1");
    assert_eq!(rig.asks().last(), Some(&("OLD".to_owned(), false)));
    assert!(rig.has("trusted-key-0") && !rig.has("trusted-key-1"));

    // They come back with another key: what can be confirmed follows.
    rig.trusts(&[key("THIRD", false), key("NEW", true)]);
    rig.peers(&[(2, PeerTrust::NewDevice, Some("THIRD"))]);
    rig.chat.key_answer.set(Some(KeyChange::Failed));
    rig.click("trusted-key-button-0");
    assert_eq!(rig.asks().last(), Some(&("THIRD".to_owned(), true)));
    assert!(rig.has("trusted-keys-error"));
    rig.click("trusted-keys-done");
    assert!(!rig.has(KEYS));
}

#[gpui::test]
fn keys_that_cannot_be_read_say_so(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.peers(&[(2, PeerTrust::Verified, Some("A"))]);
    rig.click("shield-2");
    assert!(rig.has(KEYS) && !rig.has("trusted-key-0"));
}

#[gpui::test]
fn the_warning_trusts_exactly_the_key_it_showed(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.peers(&[(3, PeerTrust::Blocked, Some("SIX"))]);
    rig.click("shield-3");
    assert!(rig.has(WARNING));
    // Another key arrives under the open dialog.
    rig.peers(&[(3, PeerTrust::Blocked, Some("SEVEN"))]);
    rig.chat.key_answer.set(Some(KeyChange::Failed));
    rig.click("identity-confirm");
    assert_eq!(rig.asks(), [("SIX".to_owned(), true)]);
    assert!(rig.has(WARNING) && rig.has("identity-error"));

    rig.chat.key_answer.set(Some(KeyChange::NotSaved));
    rig.click("identity-confirm");
    assert!(!rig.has(WARNING));
    let toasts = rig.vcx.update(|_, cx| shown(cx));
    assert_eq!(toasts.last().unwrap().kind, ToastKind::Error);

    rig.click("shield-3");
    rig.click("identity-cancel");
    assert!(!rig.has(WARNING));
    assert_eq!(rig.asks().len(), 2);
}

/// Edge case: the person turns to a key there is no room for while their
/// keys are open: the list closes, so room is not made for it unseen.
#[gpui::test]
fn the_list_closes_when_their_key_needs_the_warning(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    rig.trusts(&[key("ONE", true), key("TWO", true)]);
    rig.peers(&[(2, PeerTrust::Verified, Some("ONE"))]);
    rig.click("shield-2");
    assert!(rig.has(KEYS));
    rig.peers(&[(2, PeerTrust::Blocked, Some("SIX"))]);
    assert!(!rig.has(KEYS) && !rig.has(WARNING));
    rig.click("shield-2");
    assert!(rig.has(WARNING));
}

/// Somebody who speaks without being decrypted has a mark, also when their key
/// never came, and the call no longer calls itself secured.
#[gpui::test]
fn a_person_whose_sound_does_not_decrypt_is_marked(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let count = |rig: &mut Rig| {
        let m = rig.models.clone();
        (rig.vcx).update(|_, cx| m.read(cx).room_info(cx).unwrap().not_decrypted)
    };
    rig.peers(&[(2, PeerTrust::Verified, Some("AA"))]);
    assert!(!rig.has("not-decrypted-2") && count(&mut rig) == 0);
    let models = rig.models.clone();
    (rig.vcx).update(|_, cx| fixtures::not_decrypted(&models, &[2, 3], cx));
    rig.vcx.run_until_parked();
    assert!(rig.has("not-decrypted-2") && rig.has("not-decrypted-3"));
    assert!(rig.has("shield-3"), "no key of theirs was checked");
    assert_eq!(count(&mut rig), 2);
    let (key, shield) = (
        rig.vcx.debug_bounds("not-decrypted-2").unwrap(),
        rig.vcx.debug_bounds("shield-2").unwrap(),
    );
    assert!(key.right() <= shield.left(), "{key:?} beside {shield:?}");

    (rig.vcx).update(|_, cx| fixtures::not_decrypted(&models, &[], cx));
    rig.vcx.run_until_parked();
    assert!(!rig.has("not-decrypted-2") && !rig.has("shield-3"));
}

/// A join that waits for somebody says for whom.
#[gpui::test]
fn a_join_that_waits_for_somebody_names_them(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let models = rig.models.clone();
    let line = rig.vcx.update(|_, cx| {
        fixtures::waits_for(&models, 2, cx);
        let m = models.read(cx);
        let panel = m.voice.read(cx).panel(std::time::Instant::now()).unwrap();
        assert!(matches!(panel.phase, PanelPhase::Waiting(user) if user.get() == 2));
        let (line, _) = owncord_ui::voice::phase_line(panel.phase, panel.session, m, cx);
        let name = m.username(panel.session, UserId::new(2).unwrap(), cx);
        (line.to_string(), name.unwrap())
    });
    rig.vcx.run_until_parked();
    assert!(rig.has("voice-panel"));
    assert_eq!(
        line.0,
        format!("Waiting for {}'s connection\u{2026}", line.1)
    );
}

/// "Review key" in the notice opens the warning about the key it was about,
/// also when the call is over by then.
#[gpui::test]
fn the_notice_about_a_key_opens_its_warning(cx: &mut TestAppContext) {
    let mut rig = open(cx);
    let models = rig.models.clone();
    let session = SessionId::new(1).unwrap();
    let notice = VoiceNotice::PeerBlocked {
        session,
        peer: PeerSecurity {
            user: UserId::new(3).unwrap(),
            trust: PeerTrust::Blocked,
            safety_number: Some(Arc::from("SIX")),
            key: Some(Arc::from("SIX")),
        },
    };
    rig.vcx.update(|window, cx| {
        owncord_app::window::main::opened(Some(window.window_handle()), cx);
        window.activate_window();
        models.update(cx, |m, cx| {
            let ended = owncord_client::types::CallStatus::Idle;
            m.set_call_status(ended, std::time::Instant::now(), cx);
        });
    });
    rig.vcx.run_until_parked();
    rig.vcx.update(|_, cx| show(&notice, &models, cx));
    rig.vcx.run_until_parked();
    rig.click("toast-action");
    assert!(rig.has(WARNING));
    rig.click("identity-confirm");
    assert_eq!(rig.asks(), [("SIX".to_owned(), true)]);
}
