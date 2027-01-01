//! Deleting a channel's newest messages.

use std::rc::Rc;
use std::time::Duration;

use feat_moderation::{PurgeDialog, Purged};
use gpui::{TestAppContext, px};
use owncord_client::moderation::ModerationError;
use owncord_client::types::ChannelId;

use super::common::members::FakeMembers;
use super::common::{DialogWindow, One, TestWindow as _, session};

type Screen = DialogWindow<FakeMembers>;

/// How long the server takes to answer.
const ANSWER: Duration = Duration::from_secs(1);

fn screen(cx: &mut TestAppContext) -> Screen {
    let s = Screen::new(cx);
    s.api.answers_after(ANSWER, cx.executor());
    s
}

impl Screen {
    fn answered(&mut self) {
        self.wait(ANSWER);
    }

    fn purge(&mut self) {
        let (host, actions) = (self.overlay.clone(), Rc::clone(&self.actions));
        let of = Purged {
            session: session(1),
            channel: ChannelId::new(5).unwrap(),
            name: "#games".into(),
        };
        self.vcx
            .update(|w, cx| PurgeDialog::open(&host, actions, of, w, cx));
        self.vcx.run_until_parked();
    }
}

/// Edge case: the number is none the server takes, and Enter alone never
/// deletes.
#[gpui::test]
fn a_purge_takes_a_number_in_reach_and_only_its_button(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.purge();
    s.vcx.simulate_keystrokes("enter");
    assert!(s.api.calls().is_empty());
    for bad in ["0", "101", "ten"] {
        s.vcx.simulate_input(bad);
        s.click("mod-purge-confirm");
        assert!(
            s.shows("mod-purge-error") && s.api.calls().is_empty(),
            "{bad}"
        );
        s.click("mod-purge-count");
        s.vcx.simulate_keystrokes("ctrl-a");
    }
    s.vcx.simulate_input("20");
    assert!(!s.shows("mod-purge-error"));
    s.api.refuse(Some(ModerationError::Unconfirmed));
    s.click("mod-purge-confirm");
    s.answered();
    assert!(s.shows("mod-purge") && s.shows("mod-purge-error"));
    s.api.refuse(None);
    s.click("mod-purge-confirm");
    s.answered();
    assert_eq!(s.api.calls(), ["purge 5 20", "purge 5 20"]);
    assert!(!s.shows("mod-purge"));
}

/// A click beside the window keeps the number.
#[gpui::test]
fn a_click_beside_a_purge_keeps_it_open(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.purge();
    s.vcx.simulate_input("20");
    let beside = gpui::point(px(20.), px(780.));
    s.vcx.simulate_click(beside, gpui::Modifiers::none());
    assert!(s.shows("mod-purge"));
}

/// Edge case: the window is closed before the answer comes.
#[gpui::test]
fn a_closed_window_still_tells_how_it_ended(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    for refused in [None, Some(ModerationError::Unconfirmed)] {
        s.api.refuse(refused);
        s.purge();
        s.click("mod-purge-confirm");
        s.vcx.simulate_keystrokes("escape");
        assert!(!s.shows("mod-purge"));
        let before = s.toasts();
        s.answered();
        assert_eq!(s.toasts(), before + 1);
    }
}

/// The server signed out while the window was open.
#[gpui::test]
fn without_a_session_the_purge_window_stays(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.actions = Rc::new(One(None));
    s.purge();
    s.click("mod-purge-confirm");
    assert!(s.shows("mod-purge") && s.shows("mod-purge-error"));
}
