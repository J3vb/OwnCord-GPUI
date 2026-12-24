//! Acting on a member from their profile or menu (UI-118).

use std::rc::Rc;
use std::time::Duration;

use feat_moderation::member::{ask_sign_out, ask_time_out, ask_warn, set_role};
use feat_moderation::{BanDialog, Member, MemberActions, NicknameDialog};
use gpui::{App, Entity, TestAppContext, Window};
use owncord_client::moderation::ModerationError;
use owncord_client::types::{RoleId, UserId};
use owncord_ui::OverlayHost;

use super::common::members::FakeMembers;
use super::common::{DialogWindow, One, TestWindow as _, session};

type Screen = DialogWindow<FakeMembers>;

fn screen(cx: &mut TestAppContext) -> Screen {
    Screen::new(cx)
}

fn alex() -> Member {
    Member {
        session: session(1),
        user: UserId::new(9).unwrap(),
        name: "alex".into(),
    }
}

impl Screen {
    fn open(
        &mut self,
        what: impl FnOnce(&Entity<OverlayHost>, Rc<dyn MemberActions>, Member, &mut Window, &mut App),
    ) {
        let (host, actions) = (self.overlay.clone(), Rc::clone(&self.actions));
        self.vcx.update(|w, cx| what(&host, actions, alex(), w, cx));
        self.vcx.run_until_parked();
    }

    fn ban(&mut self, deletes: bool) {
        self.open(|host, actions, member, w, cx| {
            BanDialog::open(host, actions, member, deletes, w, cx);
        });
    }

    /// Picks the entry of the deletion menu that `downs` presses reach.
    fn delete_messages(&mut self, downs: usize) {
        self.click("mod-ban-delete");
        for _ in 0..downs {
            self.vcx.simulate_keystrokes("down");
        }
        self.vcx.simulate_keystrokes("enter");
        self.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_refused_warning_keeps_its_window_and_reason(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open(ask_warn);
    s.click("mod-act-confirm");
    assert!(s.shows("mod-act-error") && s.api.calls().is_empty());
    s.vcx.simulate_input("be kind");
    s.api.refuse(Some(ModerationError::Forbidden));
    s.click("mod-act-confirm");
    assert!(s.shows("mod-act") && s.shows("mod-act-error"));
    s.api.refuse(None);
    s.click("mod-act-confirm");
    assert!(!s.shows("mod-act"));
    assert_eq!(s.api.calls(), ["warn 9 be kind", "warn 9 be kind"]);

    s.open(ask_time_out);
    s.click("mod-length-3");
    s.click("mod-act-confirm");
    assert_eq!(s.api.calls(), ["time out 9 3600 "]);
}

#[gpui::test]
fn a_ban_goes_out_as_it_was_filled_in(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.ban(false);
    assert!(!s.shows("mod-ban-delete"), "may delete nothing");
    s.click("mod-ban-length-2");
    s.click("mod-ban-reason");
    s.vcx.simulate_input("spam");
    s.click("mod-ban-confirm");
    assert!(!s.shows("mod-ban"));
    assert_eq!(s.api.calls(), ["ban 9 Some(24) 0 spam"]);
}

/// Edge case: the server stopped deleting early. Only the very same request
/// goes on, and only for an hour.
#[gpui::test]
fn retry_sends_the_same_ban_again(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.ban(true);
    s.delete_messages(2);
    s.api.purges(10_000, false);
    s.click("mod-ban-confirm");
    assert!(s.shows("mod-ban") && s.shows("mod-ban-error"));
    let first = s.api.calls();
    assert!(first[0].starts_with("ban 9 None ") && !first[0].contains(" 0 "));

    // The fields do not count any more.
    s.click("mod-ban-length-1");
    s.click("mod-ban-reason");
    s.vcx.simulate_input("x");
    s.api.purges(3, true);
    s.click("mod-ban-confirm");
    assert_eq!(s.api.calls(), first);
    assert!(!s.shows("mod-ban"));

    s.ban(true);
    s.delete_messages(2);
    s.api.purges(10_000, false);
    s.click("mod-ban-confirm");
    // A Retry does not win time: the server counts from the first request.
    s.vcx.executor().advance_clock(Duration::from_secs(40 * 60));
    s.click("mod-ban-confirm");
    s.vcx.executor().advance_clock(Duration::from_secs(16 * 60));
    s.click("mod-ban-length-1");
    s.api.calls();
    s.click("mod-ban-confirm");
    assert!(s.api.calls()[0].starts_with("ban 9 Some(1) "), "a new ban");
}

#[gpui::test]
fn an_unanswered_ban_with_a_deletion_can_be_sent_again(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.ban(true);
    s.delete_messages(2);
    s.api.refuse(Some(ModerationError::Unconfirmed));
    s.click("mod-ban-confirm");
    s.click("mod-ban-length-4");
    s.click("mod-ban-confirm");
    let calls = s.api.calls();
    assert_eq!(calls[0], calls[1]);
    // How many went with the lost answer is not known, so none is told.
    s.api.refuse(None);
    s.api.purges(0, true);
    s.click("mod-ban-confirm");
    assert!(!s.shows("mod-ban"));
    let said = (s.vcx).update(|_, cx| owncord_ui::toast::shown(cx).pop().unwrap().message);
    assert_eq!(said, "Banned alex and deleted their recent messages.");
    s.api.calls();
    s.api.refuse(Some(ModerationError::Unconfirmed));

    // Without one, the ban can be changed after a refusal.
    s.ban(true);
    s.click("mod-ban-confirm");
    s.click("mod-ban-length-1");
    s.click("mod-ban-confirm");
    assert_eq!(s.api.calls(), ["ban 9 None 0 ", "ban 9 Some(1) 0 "]);
}

/// Edge case: the server refuses the nickname, or the window is closed before
/// it answers.
#[gpui::test]
fn a_refused_nickname_stays_and_is_told(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    let open = |s: &mut Screen| {
        s.open(|host, actions, member, w, cx| {
            NicknameDialog::open(host, actions, member, None, w, cx);
        });
        s.vcx.simulate_input("Bird");
    };
    open(&mut s);
    s.api.refuse(Some(ModerationError::Invalid));
    s.click("mod-nickname-confirm");
    assert!(s.shows("mod-nickname-error"));
    s.api.refuse(None);
    s.click("mod-nickname-confirm");
    assert!(!s.shows("mod-nickname"));
    assert_eq!(s.api.calls(), [r#"rename 9 Some("Bird")"#; 2]);

    open(&mut s);
    s.api.refuse(Some(ModerationError::Unconfirmed));
    let overlay = s.overlay.clone();
    let at = s.vcx.debug_bounds("mod-nickname-confirm").unwrap().center();
    s.vcx.simulate_click(at, gpui::Modifiers::none());
    s.vcx
        .update(|_, cx| overlay.update(cx, |o, cx| o.clear(cx)));
    s.vcx.run_until_parked();
    let told = (s.vcx).update(|_, cx| owncord_ui::toast::shown(cx).len());
    assert_eq!(told, 1, "with the same words in the window or as a toast");
}

#[gpui::test]
fn a_nickname_is_set_and_taken_away(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open(|host, actions, member, w, cx| {
        NicknameDialog::open(host, actions, member, Some("Al"), w, cx);
    });
    s.vcx.simulate_input("  Big   Bird ");
    s.vcx.simulate_keystrokes("enter");
    assert!(!s.shows("mod-nickname"));
    s.open(|host, actions, member, w, cx| {
        NicknameDialog::open(host, actions, member, Some("Al"), w, cx);
    });
    s.click("mod-nickname-reset");
    assert_eq!(
        s.api.calls(),
        [r#"rename 9 Some("Big Bird")"#, "rename 9 None"]
    );

    s.open(|host, actions, member, w, cx| {
        NicknameDialog::open(host, actions, member, None, w, cx);
    });
    assert!(!s.shows("mod-nickname-reset"), "nothing to take away");
    s.vcx.simulate_input(&"a".repeat(33));
    s.click("mod-nickname-confirm");
    assert!(s.shows("mod-nickname-error") && s.api.calls().is_empty());
}

/// The server signed out while the window was open.
#[gpui::test]
fn without_a_session_the_window_stays(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.actions = Rc::new(One(None));
    s.ban(false);
    s.click("mod-ban-confirm");
    assert!(s.shows("mod-ban-error"));
    s.click("mod-ban-cancel");
    assert!(!s.shows("mod-ban"));

    s.open(|host, actions, member, w, cx| {
        NicknameDialog::open(host, actions, member, None, w, cx);
    });
    s.click("mod-nickname-confirm");
    assert!(s.shows("mod-nickname-error"));
}

#[gpui::test]
fn signing_out_asks_first_and_a_role_does_not(cx: &mut TestAppContext) {
    let mut s = screen(cx);
    s.open(ask_sign_out);
    assert!(s.api.calls().is_empty());
    s.click("mod-sign-out-confirm");
    assert_eq!(s.api.calls(), ["sign out 9"]);
    let actions: Rc<dyn MemberActions> = s.actions.clone();
    let role = (RoleId::new(4).unwrap(), "Helper".into());
    s.vcx
        .update(|_, cx| set_role(&actions, &alex(), role, false, cx));
    s.vcx.run_until_parked();
    assert_eq!(s.api.calls(), ["role 9 4 false"]);
}
