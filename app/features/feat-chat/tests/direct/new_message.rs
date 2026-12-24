//! The "New message" picker of the Direct panel (UI-12, D-134): one pick
//! opens the DM, two or more create a group, a refusal stays in the dialog,
//! and the two races it has to survive.

use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext, px, size};
use owncord_client::DmError;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, MemberRow, PresenceRow, Rev, SessionId, UserId, UserStatus,
};
use owncord_viewmodel::fixtures;

use super::{DM, Rig, ch, open, session};

/// The sample group's channel.
const GROUP: i64 = 300;

fn u(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

impl Rig {
    /// The "+" of the Direct panel, as a click on it.
    fn open_picker(&mut self) {
        self.click("direct-button");
        self.click("dm-new");
    }

    fn picker(&mut self) -> Option<feat_chat::views::NewMessageView> {
        self.shell
            .read_with(&self.vcx, |s, cx| s.new_message_dialog(cx))
    }

    /// The groups asked for so far: (recipients, name).
    fn created(&self) -> Vec<(Vec<UserId>, String)> {
        self.sent
            .5
            .borrow()
            .iter()
            .map(|(_, r, n)| (r.clone(), n.clone()))
            .collect()
    }

    /// Gives the oldest unanswered create its answer.
    fn answer_create(&mut self, result: Result<ChannelId, DmError>) {
        let done = self.sent.6.borrow_mut().remove(0);
        self.vcx.update(|_, cx| done(result, cx));
        self.vcx.run_until_parked();
    }

    /// The server's members become owl (the viewer, 1) and `n` others,
    /// "m01", "m02", ... (2, 3, ...), all online.
    fn crowd(&mut self, n: i64) {
        let members: Vec<_> = std::iter::once((1, "owl".to_owned()))
            .chain((1..=n).map(|i| (i + 1, format!("m{i:02}"))))
            .map(|(id, name)| {
                (
                    Arc::new(MemberRow::new(u(id), &name)),
                    Arc::new(PresenceRow::new(UserStatus::Online)),
                )
            })
            .collect();
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(60),
                        vec![DeltaKind::MembersSnapshot {
                            members: members.into(),
                        }],
                    ),
                    cx,
                );
            });
        });
        self.vcx.run_until_parked();
    }

    /// The DM list holds the group the client made.
    fn hold_group(&mut self) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            fixtures::set_dms(
                &models,
                session(),
                vec![
                    fixtures::group(GROUP, "Road trip", Some(1), &[2, 3], "hi"),
                    fixtures::dm(DM, "ann0", 2, "hello 0"),
                ],
                cx,
            );
        });
        self.vcx.run_until_parked();
    }

    pub(super) fn main_channel(&mut self) -> Option<ChannelId> {
        self.vcx
            .read_entity(&self.models, |m, cx| m.navigator.read(cx).main_channel())
    }
}

/// "+" in the Direct panel opens the picker over the server's members but
/// the viewer; the search filters; one pick opens that DM and closes the
/// picker, and no group is asked for.
#[gpui::test]
fn a_row_of_the_picker_fills_the_list(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.crowd(3);
    r.open_picker();
    let list = r.bounds("new-message-list").size.width;
    assert!(r.bounds("new-message-pick-0").size.width > list * 0.9);
}

#[gpui::test]
fn one_pick_opens_the_dm(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.click("direct-button");
    assert!(r.drawn("dm-new"), "the panel's header has the button");
    r.click("dm-new");
    assert!(!r.drawn("direct-panel"), "the panel steps aside");
    let v = r.picker().expect("the picker is open");
    // Owl is the viewer; everyone else is online, in name order.
    assert_eq!(v.listed, ["fox", "heron", "lynx", "otter"]);
    assert!(v.picked.is_empty() && v.error.is_none() && !v.busy);
    // Nothing picked, nothing to confirm.
    r.click("new-message-confirm");
    assert!(r.sent.2.borrow().is_empty() && r.created().is_empty());
    assert!(r.drawn("new-message-confirm"), "the picker stays");

    r.click("new-message-search");
    r.vcx.simulate_input("OT");
    assert_eq!(r.picker().map(|v| v.listed), Some(vec!["otter".to_owned()]));
    r.click("new-message-pick-0");
    let v = r.picker().unwrap();
    assert_eq!(v.picked, [u(5)]);
    assert_eq!(v.confirm, "Create DM");
    assert!(
        !v.name_shown && !r.drawn("new-message-name"),
        "a DM has no name"
    );
    r.click("new-message-confirm");
    assert_eq!(r.sent.2.borrow().as_slice(), [(session(), u(5))]);
    assert!(r.created().is_empty(), "one pick is not a group");
    assert!(!r.drawn("new-message-confirm"), "the picker closed");
    assert!(r.picker().is_none());
}

/// Two picks make a group: the name field appears, the button counts the
/// viewer, and the request carries the picks in order with the name
/// trimmed and its spaces collapsed. The group opens in the popup when the
/// client answers.
#[gpui::test]
fn two_picks_create_a_group_with_the_collapsed_name(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-2");
    r.click("new-message-pick-0");
    let v = r.picker().unwrap();
    assert_eq!(v.picked, [u(4), u(2)]);
    assert!(v.name_shown && r.drawn("new-message-name"));
    assert_eq!(v.confirm, "Create group DM (3)");
    r.click("new-message-name");
    r.vcx.simulate_input("  Road \u{3000}  trip  ");
    r.click("new-message-confirm");
    assert_eq!(r.created(), [(vec![u(4), u(2)], "Road trip".to_owned())]);
    assert!(r.sent.2.borrow().is_empty(), "no DM was opened");
    let v = r.picker().unwrap();
    assert!(v.busy, "the picker waits for the answer");
    assert_eq!(r.open_dm(), None);

    r.hold_group();
    r.answer_create(Ok(ch(GROUP)));
    assert!(!r.drawn("new-message-confirm"), "an accepted create closes");
    assert_eq!(r.open_dm(), Some(ch(GROUP)), "the group is in the popup");
    assert_eq!(r.tabs().first(), Some(&ch(GROUP)));
    assert!(r.drawn("dm-popup"));

    // Unpicking back to one pick hides the name again.
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    assert!(r.drawn("new-message-name"));
    r.click("new-message-pick-1");
    assert!(!r.drawn("new-message-name"));
    assert_eq!(r.picker().unwrap().confirm, "Create DM");
}

/// A name past 100 characters is not sent: the dialog says so and keeps
/// everything.
#[gpui::test]
fn a_name_over_the_limit_is_not_sent(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-name");
    r.vcx.simulate_input(&"a".repeat(101));
    r.click("new-message-confirm");
    assert!(r.created().is_empty());
    let v = r.picker().unwrap();
    assert_eq!(
        v.error.as_deref(),
        Some("Group name must be at most 100 characters.")
    );
    assert_eq!(v.picked.len(), 2);
    assert!(!v.busy);
}

/// A group holds ten, the viewer included: the picker takes nine picks and
/// ignores a tenth; unpicking frees a slot.
#[gpui::test]
fn the_picker_stops_at_nine_picks(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.crowd(12);
    r.open_picker();
    assert_eq!(r.picker().map(|v| v.listed.len()), Some(12));
    // The list scrolls inside 300 px, so each person is found by name.
    let toggle = |r: &mut Rig, n: i64| {
        r.click("new-message-search");
        r.vcx.simulate_keystrokes("ctrl-a backspace");
        r.vcx.simulate_input(&format!("m{n:02}"));
        r.click("new-message-pick-0");
    };
    for n in 1..=9 {
        toggle(&mut r, n);
    }
    let v = r.picker().unwrap();
    assert_eq!(v.picked.len(), 9);
    assert_eq!(v.confirm, "Create group DM (10)", "nine and the viewer");
    // The tenth person is not taken.
    toggle(&mut r, 12);
    assert!(!r.picker().unwrap().picked.contains(&u(13)));
    assert_eq!(r.picker().unwrap().picked.len(), 9);
    // Unpicking one frees a slot.
    toggle(&mut r, 1);
    assert_eq!(r.picker().unwrap().picked.len(), 8);
    toggle(&mut r, 12);
    assert!(r.picker().unwrap().picked.contains(&u(13)));
    // The request carries all nine.
    r.click("new-message-confirm");
    assert_eq!(r.created().first().map(|c| c.0.len()), Some(9));
}

/// Each pick is a chip under the search field, also when the search hides
/// its row; a click on it takes the pick back and typing goes on.
#[gpui::test]
fn a_chip_takes_its_pick_back(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-3");
    assert!(r.drawn("new-message-chip-2") && r.drawn("new-message-chip-5"));
    r.vcx.simulate_input("he");
    assert_eq!(r.picker().unwrap().listed, ["heron"]);
    r.click("new-message-chip-2");
    assert_eq!(r.picker().unwrap().picked, [u(5)]);
    assert!(!r.drawn("new-message-chip-2"));
    r.vcx.simulate_input("r");
    assert_eq!(r.picker().unwrap().listed, ["heron"], "still typing");

    // Someone who leaves the server loses the chip and the slot.
    r.crowd(2);
    assert_eq!(r.picker().unwrap().picked, []);
    assert!(!r.drawn("new-message-chip-5"));
}

/// The search finds people by the username a nickname hides.
#[gpui::test]
fn the_search_finds_a_username(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let models = r.models.clone();
    r.vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let member = Arc::new(MemberRow::new(u(2), "fox").with_display_name(Some("Red")));
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(60),
                    vec![DeltaKind::MemberChanged { row: member }],
                ),
                cx,
            );
        });
    });
    r.open_picker();
    r.vcx.simulate_input("fox");
    assert_eq!(r.picker().unwrap().listed, ["Red"]);
}

/// Down leaves the search for the list, Enter and Space pick there, and Up
/// on the first row goes back to the search.
#[gpui::test]
fn the_arrow_keys_reach_the_list_and_back(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.vcx.simulate_keystrokes("down space");
    assert_eq!(r.picker().unwrap().picked, [u(2)]);
    r.vcx.simulate_keystrokes("down down enter");
    assert_eq!(r.picker().unwrap().picked, [u(2), u(4)]);
    r.vcx.simulate_keystrokes("end down enter");
    assert_eq!(r.picker().unwrap().picked, [u(2), u(4), u(5)]);
    r.vcx.simulate_keystrokes("home space up");
    assert_eq!(r.picker().unwrap().picked, [u(4), u(5)]);
    assert!(r.created().is_empty());
    r.vcx.simulate_input("ot");
    assert_eq!(r.picker().unwrap().listed, ["otter"], "Up went back");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.created(), [(vec![u(4), u(5)], String::new())]);
}

/// The server's refusal shows in the dialog in the current client's words;
/// the picks and the typed name stay, and a second try sends again.
#[gpui::test]
fn a_refusal_keeps_the_picks_and_shows_the_words(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-name");
    r.vcx.simulate_input("Trip");
    r.click("new-message-confirm");
    r.answer_create(Err(DmError::Refused));
    let v = r.picker().unwrap();
    assert_eq!(
        v.error.as_deref(),
        Some(
            "One of these people can't be added right now. A pending message request can cause this."
        )
    );
    assert_eq!(v.picked, [u(2), u(3)]);
    assert!(!v.busy);
    assert!(r.drawn("new-message-error") && r.drawn("new-message-name"));
    assert_eq!(r.open_dm(), None, "nothing opened");

    // Another failure says the generic words; picking again clears them.
    r.click("new-message-confirm");
    assert_eq!(r.created().len(), 2, "the picks were kept for a retry");
    assert_eq!(r.created()[1], (vec![u(2), u(3)], "Trip".to_owned()));
    r.answer_create(Err(DmError::Failed));
    assert_eq!(
        r.picker().unwrap().error.as_deref(),
        Some("Couldn't create the group DM. Try again.")
    );
    r.click("new-message-pick-2");
    assert_eq!(r.picker().unwrap().error, None);
}

/// Escape and Cancel close the picker and send nothing.
#[gpui::test]
fn escape_and_cancel_close_without_sending(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("new-message-confirm") && r.picker().is_none());
    r.open_picker();
    assert!(
        r.picker().unwrap().picked.is_empty(),
        "a new picker starts empty"
    );
    r.click("new-message-pick-0");
    r.click("new-message-cancel");
    assert!(!r.drawn("new-message-confirm"));
    assert!(r.sent.2.borrow().is_empty() && r.created().is_empty());
}

/// Enter in the search box confirms when there is a pick, and does
/// nothing when there is none.
#[gpui::test]
fn enter_confirms_when_allowed(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.vcx.simulate_keystrokes("enter");
    assert!(r.drawn("new-message-confirm"), "nothing to confirm yet");
    r.click("new-message-pick-3");
    r.click("new-message-search");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.sent.2.borrow().as_slice(), [(session(), u(5))]);
    assert!(!r.drawn("new-message-confirm"));
}

/// A group made in a window too narrow for a popup opens in the main chat,
/// as a pick in the Direct panel does.
#[gpui::test]
fn a_group_made_in_a_narrow_window_opens_in_the_main_chat(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(700.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-confirm");
    r.hold_group();
    r.answer_create(Ok(ch(GROUP)));
    assert_eq!(r.main_channel(), Some(ch(GROUP)));
    assert!(!r.drawn("dm-popup"));
}

// ---- the two races ---------------------------------------------------------

/// The viewer leaves the server while the picker is open, or while its
/// create is in flight: the picker closes and sends nothing, and the answer
/// of a create does not show the group on the server the viewer is on now.
#[gpui::test]
fn a_server_switch_closes_the_picker_and_a_late_reply_opens_nothing(cx: &mut TestAppContext) {
    let other = SessionId::new(4).unwrap();
    // The picker is open.
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.nav(|n| n.open_server(other));
    r.vcx.run_until_parked();
    assert!(
        !r.drawn("new-message-confirm") && r.picker().is_none(),
        "the picker went with the server"
    );
    assert!(r.created().is_empty() && r.sent.2.borrow().is_empty());

    // The session ends under the picker.
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.nav(|n| n.session_ended(session()));
    r.vcx.run_until_parked();
    assert!(!r.drawn("new-message-confirm") && r.picker().is_none());

    // The create is in flight.
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-confirm");
    assert_eq!(r.created().len(), 1);
    r.nav(|n| n.open_server(other));
    r.vcx.run_until_parked();
    assert!(!r.drawn("new-message-confirm"), "the picker closed");
    r.hold_group();
    r.answer_create(Ok(ch(GROUP)));
    assert_eq!(
        r.open_dm(),
        None,
        "the group is not shown on the other server"
    );
    assert_eq!(r.main_channel(), None);
    assert!(r.tabs().is_empty(), "and it got no tab there");
    // Back on the server it was made on, the group is in its list as usual.
    r.nav(|n| n.open_server(session()));
    r.vcx.run_until_parked();
    assert_eq!(r.open_dm(), None);
}

/// The viewer cancels the picker while its create is in flight and opens
/// another conversation: that one stays, and the group gets its tab.
#[gpui::test]
fn a_late_group_does_not_take_over_another_conversation(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-confirm");
    r.open_tab(0);
    r.hold_group();
    r.answer_create(Ok(ch(GROUP)));
    assert_eq!(r.open_dm(), Some(ch(DM)));
    assert_eq!(r.tabs(), [ch(GROUP), ch(DM)]);
}

/// Enter twice in a row sends one request: the second finds the picker
/// waiting for the first.
#[gpui::test]
fn a_double_confirm_sends_one_create(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.open_picker();
    r.click("new-message-pick-0");
    r.click("new-message-pick-1");
    r.click("new-message-search");
    r.vcx.simulate_keystrokes("enter enter");
    assert_eq!(r.created().len(), 1, "one create for two Enters");
    // Nor does the button, nor a pick, while it waits.
    r.click("new-message-confirm");
    r.click("new-message-pick-2");
    assert_eq!(r.created().len(), 1);
    assert_eq!(r.picker().unwrap().picked, [u(2), u(3)]);
    r.answer_create(Err(DmError::TimedOut));
    assert!(!r.picker().unwrap().busy, "a refusal frees the picker");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.created().len(), 2, "and Enter sends again");
}
