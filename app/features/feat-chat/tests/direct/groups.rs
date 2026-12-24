//! Group DM screens (UI-12, D-133): the rows of a group's events, the member
//! panel, the DM menus, Rename, Leave, Add People, and the two races a group
//! screen has to survive.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use feat_chat::DmAction;
use gpui::{AppContext as _, TestAppContext, WeakEntity, px, size};
use owncord_client::DmError;
use owncord_client::types::{
    ChatMessageKind, DeltaGroup, DeltaKind, DmRow, GroupEvent, MessageRow, PicturePlace, Rev,
    SessionId, UserId, WindowKey,
};
use owncord_ui::MenuItem;
use owncord_viewmodel::fixtures;

use super::{DM, Rig, ch, open_rows, session};

/// The sample group's channel.
const GROUP: i64 = 200;

fn u(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

/// The sample people: owl 1 (the viewer), fox 2, heron 3, lynx 4, otter 5.
pub(super) fn group(owner: Option<i64>, name: &str, peers: &[i64]) -> Arc<DmRow> {
    fixtures::group(GROUP, name, owner, peers, "hi")
}

/// A shell whose DM list is a 1:1 DM with ann0 and `rows` (the group's).
pub(super) fn open_group(
    cx: &mut TestAppContext,
    window: gpui::Size<gpui::Pixels>,
    group: Arc<DmRow>,
) -> Rig {
    let mut r = open_rows(
        cx,
        window,
        vec![group, fixtures::dm(DM, "ann0", 2, "hello 0")],
    );
    show_group(&mut r);
    r
}

/// The group in the main pane.
fn show_group(r: &mut Rig) {
    r.nav(|n| n.open_channel(session(), ch(GROUP)));
    r.vcx.run_until_parked();
}

/// Replaces the DM list with the 1:1 DM and `rows`.
fn set_dms(r: &mut Rig, rows: Vec<Arc<DmRow>>) {
    let models = r.models.clone();
    r.vcx
        .update(|_, cx| fixtures::set_dms(&models, session(), rows, cx));
    r.vcx.run_until_parked();
}

impl Rig {
    fn weak(&self) -> WeakEntity<feat_chat::ServerShell> {
        self.shell.downgrade()
    }

    /// The changes asked of the client so far.
    pub(super) fn asked(&self) -> Vec<DmAction> {
        self.sent
            .3
            .borrow()
            .iter()
            .map(|(_, a)| a.clone())
            .collect()
    }

    /// Gives the oldest unanswered change its answer.
    pub(super) fn answer(&mut self, result: Result<(), DmError>) {
        let done = self.sent.4.borrow_mut().remove(0);
        self.vcx.update(|_, cx| done(result, cx));
        self.vcx.run_until_parked();
    }

    fn member_menu(&mut self, user: i64) -> Vec<MenuItem> {
        let weak = self.weak();
        self.shell
            .read_with(&self.vcx, |s, cx| s.group_member_menu(&weak, u(user), cx))
    }

    pub(super) fn dm_menu(&mut self, channel: i64) -> Vec<MenuItem> {
        self.shell.read_with(&self.vcx, |s, cx| {
            s.dock().read(cx).dm_menu(ch(channel), cx)
        })
    }

    /// Picks the entry labelled `label`, as a click on it does.
    pub(super) fn pick(&mut self, items: &[MenuItem], label: &str) {
        let item = items
            .iter()
            .find(|i| i.label() == label)
            .unwrap_or_else(|| panic!("no {label:?} in {:?}", labels(items)));
        self.vcx.update(|window, cx| item.activate(window, cx));
        self.vcx.run_until_parked();
    }

    fn members(&mut self) -> Option<Vec<(String, bool)>> {
        self.shell
            .read_with(&self.vcx, |s, cx| s.group_panel_members(cx))
    }

    /// What the toasts say, oldest first.
    pub(super) fn toasts(&mut self) -> Vec<String> {
        self.vcx
            .update(|_, cx| owncord_ui::toast::shown(cx))
            .into_iter()
            .map(|t| t.message)
            .collect()
    }

    pub(super) fn rename(&mut self) -> Option<(String, Option<String>)> {
        self.shell.read_with(&self.vcx, |s, cx| s.rename_dialog(cx))
    }

    fn add_dialog(&mut self) -> Option<(Vec<String>, Vec<UserId>, Option<String>)> {
        self.shell
            .read_with(&self.vcx, |s, cx| s.add_people_dialog(cx))
    }

    /// Adds `rows` to the group's window as the server would send them.
    fn append(&mut self, rev: u64, rows: Vec<Arc<MessageRow>>) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                m.apply_group(
                    DeltaGroup::new(
                        session(),
                        Rev(rev),
                        vec![DeltaKind::MessagesAppended {
                            window: WindowKey(ch(GROUP)),
                            rows,
                        }],
                    ),
                    cx,
                );
            });
        });
        self.vcx.run_until_parked();
    }
}

pub(super) fn labels(items: &[MenuItem]) -> Vec<&str> {
    items.iter().map(MenuItem::label).collect()
}

fn event(target: Option<i64>, name: Option<&str>, icon_removed: Option<bool>) -> GroupEvent {
    GroupEvent {
        target_user_id: target.map(u),
        name: name.map(str::to_owned),
        icon_removed,
    }
}

// ---- rows --------------------------------------------------------------

/// The five group kinds are one line each, with the current client's
/// words: "You" for the viewer, people named from the group and then the
/// server, a group's name as plain text, and a rename that clears the name.
#[gpui::test]
fn group_rows_say_what_happened(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let rows: Vec<Arc<MessageRow>> = vec![
        fixtures::group_row(
            GROUP,
            1,
            2,
            ChatMessageKind::GroupAdd,
            event(Some(3), None, None),
        ),
        // lynx is no member of the group, but the server's list knows them.
        fixtures::group_row(
            GROUP,
            2,
            1,
            ChatMessageKind::GroupRemove,
            event(Some(4), None, None),
        ),
        fixtures::group_row(
            GROUP,
            3,
            3,
            ChatMessageKind::GroupLeave,
            event(None, None, None),
        ),
        fixtures::group_row(
            GROUP,
            4,
            2,
            ChatMessageKind::GroupRename,
            event(None, Some("Trip **to** <@3> @everyone"), None),
        ),
        fixtures::group_row(
            GROUP,
            5,
            2,
            ChatMessageKind::GroupRename,
            event(None, Some(""), None),
        ),
        fixtures::group_row(
            GROUP,
            6,
            3,
            ChatMessageKind::GroupIcon,
            event(None, None, Some(true)),
        ),
        // Nobody knows user 9; the viewer is added by fox.
        fixtures::group_row(
            GROUP,
            7,
            2,
            ChatMessageKind::GroupAdd,
            event(Some(9), None, None),
        ),
        fixtures::group_row(
            GROUP,
            8,
            2,
            ChatMessageKind::GroupAdd,
            event(Some(1), None, None),
        ),
    ];
    r.append(2, rows.clone());
    let said: Vec<Option<String>> = rows
        .iter()
        .map(|row| r.shell.read_with(&r.vcx, |s, cx| s.kind_row_text(row, cx)))
        .collect();
    assert_eq!(
        said.into_iter().map(Option::unwrap).collect::<Vec<_>>(),
        [
            "fox added heron to the group",
            "You removed lynx from the group",
            "heron left the group",
            "fox changed the group name: Trip **to** <@3> @everyone",
            "fox removed the group name",
            "heron removed the group icon",
            "fox added Unknown user to the group",
            "fox added You to the group",
        ]
    );
    // Each is a line of its own, not a message.
    for ix in 0..rows.len() {
        let name: &'static str = Box::leak(format!("kind-row-{ix}").into_boxed_str());
        assert!(r.drawn(name), "{name}");
        let msg: &'static str = Box::leak(format!("message-row-{ix}").into_boxed_str());
        assert!(!r.drawn(msg), "{msg}");
    }
}

// ---- the member panel ----------------------------------------------------

/// The main pane on a group shows its people in the right panel, the
/// viewer first, a crown on the owner; the owner gets a menu on the others
/// and Add People; a non-owner gets neither the menu nor its button.
#[gpui::test]
fn the_main_pane_on_a_group_shows_its_members_with_a_crown(cx: &mut TestAppContext) {
    // The viewer owns it.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    assert!(
        r.drawn("group-panel"),
        "the group's people, not the server's"
    );
    assert_eq!(
        r.members(),
        Some(vec![
            ("owl".to_owned(), true),
            ("fox".to_owned(), false),
            ("heron".to_owned(), false)
        ])
    );
    assert!(r.drawn("group-owner-1") && !r.drawn("group-owner-2"));
    assert!(r.drawn("group-add-people"));
    assert!(r.drawn("group-member-actions-2") && r.drawn("group-member-actions-3"));
    assert!(!r.drawn("group-member-actions-1"), "not on yourself");
    let others = r.member_menu(2);
    assert_eq!(labels(&others), ["Make group owner", "Remove from group"]);
    assert!(r.member_menu(1).is_empty(), "no menu on yourself");

    // Someone else owns it: the same people, the crown moves, no owner
    // items at all.
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    assert!(r.drawn("group-owner-2") && !r.drawn("group-owner-1"));
    assert!(r.drawn("group-add-people"), "any member may add people");
    assert!(!r.drawn("group-member-actions-2") && !r.drawn("group-member-actions-3"));
    assert!(r.member_menu(2).is_empty() && r.member_menu(3).is_empty());

    // A server that reports no owner has no add route and no crown.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(None, "", &[2, 3]));
    assert!(r.drawn("group-panel") && !r.drawn("group-add-people"));
    assert!(r.drawn("group-member-1") && !r.drawn("group-owner-1"));

    // A channel (and a 1:1 DM) in the main pane has the server's list.
    r.nav(|n| n.open_channel(session(), ch(fixtures::GENERAL)));
    r.vcx.run_until_parked();
    assert!(r.drawn("member-list") && !r.drawn("group-panel"));
    r.nav(|n| n.open_channel(session(), ch(DM)));
    r.vcx.run_until_parked();
    assert!(r.drawn("member-list") && !r.drawn("group-panel"));
}

/// The panel is where the right panel is: not in a narrow layout until the
/// toggle opens it, and the popup never has one.
#[gpui::test]
fn the_member_panel_is_only_where_the_right_panel_is(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1000.), px(720.)), group(Some(1), "", &[2, 3]));
    assert!(!r.drawn("group-panel"), "folded below 1280 px");
    r.vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    r.vcx.run_until_parked();
    assert!(r.drawn("member-overlay") && r.drawn("group-panel"));
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("group-panel"));

    // A group in the popup, a channel in the main pane: no member panel
    // for the popup.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    r.nav(|n| n.open_channel(session(), ch(fixtures::GENERAL)));
    r.nav(|n| n.open_dm_popup(ch(GROUP)));
    r.vcx.run_until_parked();
    assert!(r.drawn("dm-popup"));
    assert!(r.drawn("member-list") && !r.drawn("group-panel"));
}

/// Remove From Group asks first (Cancel changes nothing), then removes;
/// Make Group Owner the same; a refusal shows its words.
#[gpui::test]
fn the_owner_removes_and_hands_on_after_a_confirm(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let menu = r.member_menu(2);
    r.pick(&menu, "Remove from group");
    assert!(r.drawn("group-remove-confirm"), "it asks first");
    assert!(r.asked().is_empty());
    r.click("group-remove-cancel");
    assert!(!r.drawn("group-remove-confirm") && r.asked().is_empty());

    r.pick(&menu, "Remove from group");
    r.click("group-remove-confirm");
    assert!(!r.drawn("group-remove-confirm"));
    assert_eq!(
        r.asked(),
        [DmAction::RemoveMember {
            channel: ch(GROUP),
            user: u(2)
        }]
    );
    // The server says no: its words show where the owner is looking.
    r.answer(Err(DmError::Refused));
    assert_eq!(r.toasts(), ["Only the group owner can do that."]);

    let menu = r.member_menu(3);
    r.pick(&menu, "Make group owner");
    assert!(r.drawn("group-owner-confirm"));
    r.click("group-owner-confirm");
    assert_eq!(
        r.asked()[1],
        DmAction::TransferOwner {
            channel: ch(GROUP),
            user: u(3)
        }
    );
    r.answer(Err(DmError::NotFound));
    assert_eq!(
        r.toasts(),
        [
            "Only the group owner can do that.",
            "That person isn't in this group any more."
        ]
    );
}

// ---- menus -------------------------------------------------------------

/// The group's icon is picked and removed from its menu; a server that names
/// no owner has none.
#[gpui::test]
fn a_group_icon_is_changed_and_removed(cx: &mut TestAppContext) {
    let mut with_icon = (*group(Some(1), "", &[2, 3])).clone();
    with_icon.icon = Arc::from("/api/v1/files/icon");
    let mut r = open_group(cx, size(px(1280.), px(720.)), Arc::new(with_icon));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let to = Rc::clone(&sent);
    r.vcx.update(|_, cx| {
        let send = move |_, place, picture: Option<Arc<[u8]>>| {
            to.borrow_mut().push((place, picture.is_some()));
            Box::pin(std::future::ready(Ok(()))) as _
        };
        owncord_services::init_picture_upload(Rc::new(send), cx);
    });
    let menu = r.dm_menu(GROUP);
    r.pick(&menu, "Remove group icon");
    assert_eq!(*sent.borrow(), [(PicturePlace::GroupIcon(GROUP), false)]);
    assert_eq!(r.toasts(), ["Group icon removed"]);
    r.pick(&menu, "Change group icon");
    assert!(r.vcx.did_prompt_for_paths());
    r.vcx.simulate_path_prompt_response(|_| None);

    set_dms(&mut r, vec![group(None, "", &[2, 3])]);
    let menu = r.dm_menu(GROUP);
    assert_eq!(
        labels(&menu),
        ["Mute conversation", "Rename group", "Leave group"]
    );
}

/// A group's tab and Chats row offer Rename Group, its icon and Leave Group;
/// a 1:1 DM Close DM, which closes at once.
#[gpui::test]
fn the_dm_menus_offer_what_exists(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    assert_eq!(
        labels(&r.dm_menu(GROUP)),
        [
            "Mute conversation",
            "Rename group",
            "Change group icon",
            "Leave group"
        ]
    );
    let one = r.dm_menu(DM);
    assert_eq!(labels(&one), ["Mute conversation", "Close DM"]);
    assert!(r.dm_menu(999).is_empty(), "no DM, no menu");
    r.pick(&one, "Close DM");
    assert_eq!(r.asked(), [DmAction::Close { channel: ch(DM) }]);
    r.answer(Err(DmError::Failed));
    assert_eq!(
        r.toasts(),
        ["Couldn't leave the conversation. You are still in it. Try again."]
    );

    // A refusal that arrives after the server left the screen says nothing.
    r.pick(&one, "Close DM");
    r.vcx.update(|_, cx| owncord_ui::toast::clear(cx));
    r.nav(|n| n.session_ended(session()));
    r.answer(Err(DmError::Failed));
    assert!(r.toasts().is_empty());
}

/// Leave Group asks, Cancel keeps the group, Leave closes it.
#[gpui::test]
fn leave_asks_then_closes_the_dm(cx: &mut TestAppContext) {
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    let menu = r.dm_menu(GROUP);
    r.pick(&menu, "Leave group");
    assert!(r.drawn("dm-leave-confirm") && r.asked().is_empty());
    r.click("dm-leave-cancel");
    assert!(!r.drawn("dm-leave-confirm") && r.asked().is_empty());
    r.pick(&menu, "Leave group");
    r.click("dm-leave-confirm");
    assert_eq!(r.asked(), [DmAction::Close { channel: ch(GROUP) }]);
    r.answer(Ok(()));
    assert!(r.toasts().is_empty());
}

/// Rename Group: a one-line dialog with the name in it; Save (and Enter)
/// sends the trimmed name, an empty field clears it, Escape sends nothing,
/// and a refusal stays in the dialog with the typed name.
#[gpui::test]
fn the_rename_dialog_sends_the_trimmed_name(cx: &mut TestAppContext) {
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    let menu = r.dm_menu(GROUP);
    r.pick(&menu, "Rename group");
    assert_eq!(r.rename(), Some(("Trip".to_owned(), None)));
    assert!(r.drawn("group-rename-confirm"));
    let focused = r
        .vcx
        .update(|w, cx| r.shell.read(cx).rename_field_focused(w, cx));
    assert_eq!(focused, Some(true), "typing goes into the field");

    // Escape closes it and sends nothing.
    r.vcx.simulate_keystrokes("escape");
    assert!(!r.drawn("group-rename-confirm") && r.rename().is_none());
    assert!(r.asked().is_empty());

    // Enter sends the name as the server stores it.
    r.pick(&menu, "Rename group");
    r.vcx.simulate_keystrokes("ctrl-a");
    r.vcx.simulate_input("  Lake \t trip  ");
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(
        r.asked(),
        [DmAction::Rename {
            channel: ch(GROUP),
            name: "Lake trip".to_owned()
        }]
    );
    // The server did not take it: the line shows, the name stays, and the
    // dialog stays to try again.
    r.answer(Err(DmError::Rejected));
    let (typed, line) = r.rename().unwrap();
    assert_eq!(
        line.as_deref(),
        Some("Couldn't rename the group. It keeps its old name. Try again.")
    );
    assert_eq!(
        typed.split_whitespace().collect::<Vec<_>>(),
        ["Lake", "trip"]
    );
    // Editing clears the refusal; empty clears the group's name.
    r.vcx.simulate_keystrokes("ctrl-a backspace");
    assert_eq!(r.rename(), Some((String::new(), None)));
    r.click("group-rename-confirm");
    assert_eq!(
        r.asked()[1],
        DmAction::Rename {
            channel: ch(GROUP),
            name: String::new()
        }
    );
    r.answer(Ok(()));
    assert!(
        !r.drawn("group-rename-confirm"),
        "an accepted name closes it"
    );

    // Cancel sends nothing; a name over 100 characters is not sent.
    r.pick(&menu, "Rename group");
    r.click("group-rename-cancel");
    assert!(!r.drawn("group-rename-confirm"));
    r.pick(&menu, "Rename group");
    r.vcx.simulate_keystrokes("ctrl-a");
    r.vcx.simulate_input(&"x".repeat(101));
    r.click("group-rename-confirm");
    assert_eq!(
        r.rename().and_then(|(_, e)| e).as_deref(),
        Some("Group name must be at most 100 characters.")
    );
    assert_eq!(r.asked().len(), 2, "nothing more was sent");
}

// ---- add people ----------------------------------------------------------

/// Add People lists the server's members who are not in the group (the
/// viewer neither), filters by name, takes several, and adds them.
#[gpui::test]
fn add_people_excludes_the_members_and_adds_the_picked(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(2), "", &[2, 3]));
    r.click("group-add-people");
    // Everyone but owl (you), fox and heron (members).
    assert_eq!(
        r.add_dialog(),
        Some((vec!["lynx".to_owned(), "otter".to_owned()], vec![], None))
    );
    // Nothing picked, nothing to add.
    r.click("group-pick-confirm");
    assert!(r.asked().is_empty());
    r.click("group-search");
    r.vcx.simulate_input("OT");
    assert_eq!(r.add_dialog().map(|d| d.0), Some(vec!["otter".to_owned()]));
    r.vcx.simulate_keystrokes("ctrl-a backspace");
    r.click("group-pick-0");
    r.click("group-pick-1");
    assert_eq!(r.add_dialog().map(|d| d.1), Some(vec![u(4), u(5)]));
    r.click("group-pick-0");
    assert_eq!(
        r.add_dialog().map(|d| d.1),
        Some(vec![u(5)]),
        "a second click unpicks"
    );
    r.click("group-pick-0");
    r.click("group-pick-confirm");
    assert_eq!(
        r.asked(),
        [DmAction::AddMembers {
            channel: ch(GROUP),
            users: vec![u(5), u(4)]
        }]
    );
    // The group turned out full: its words show and the picks stay.
    r.answer(Err(DmError::Full));
    assert_eq!(
        r.add_dialog(),
        Some((
            vec!["lynx".to_owned(), "otter".to_owned()],
            vec![u(5), u(4)],
            Some("This group is full.".to_owned())
        ))
    );
    r.click("group-pick-confirm");
    r.answer(Ok(()));
    assert!(
        !r.drawn("group-pick-confirm"),
        "an accepted add closes the picker"
    );
    // Cancel changes nothing.
    r.click("group-add-people");
    r.click("group-pick-cancel");
    assert!(!r.drawn("group-pick-confirm"));
    assert_eq!(r.asked().len(), 2);
    // Closed before the answer, a refusal is told all the same.
    r.click("group-add-people");
    r.click("group-pick-0");
    r.click("group-pick-confirm");
    r.click("group-pick-cancel");
    assert!(!r.drawn("group-pick-confirm"));
    r.answer(Err(DmError::Full));
    assert_eq!(r.toasts(), ["This group is full."]);
}

/// A group with room for one more takes one pick: the group stays at ten.
#[gpui::test]
fn add_people_stops_at_the_groups_room(cx: &mut TestAppContext) {
    // Owl and fox plus seven who are not on the server's list: nine people.
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(1), "", &[2, 6, 7, 8, 9, 10, 11, 12]),
    );
    r.click("group-add-people");
    assert_eq!(
        r.add_dialog().map(|d| d.0.len()),
        Some(3),
        "heron, lynx, otter"
    );
    r.click("group-pick-0");
    r.click("group-pick-1");
    assert_eq!(
        r.add_dialog().map(|d| d.1),
        Some(vec![u(3)]),
        "only one more fits"
    );
    // A full group offers no Add People at all.
    set_dms(
        &mut r,
        vec![group(Some(1), "", &[2, 6, 7, 8, 9, 10, 11, 12, 13])],
    );
    assert!(!r.drawn("group-add-people"));
    // The picker that was open checks again before it sends.
    r.click("group-pick-confirm");
    assert!(r.asked().is_empty(), "nothing was sent to a full group");
    assert_eq!(
        r.add_dialog().and_then(|d| d.2).as_deref(),
        Some("Something went wrong. Try again.")
    );
}

/// Someone picked who joins the group while the picker is open stops
/// holding a slot: another person can still be picked.
#[gpui::test]
fn a_pick_who_joins_meanwhile_frees_their_slot(cx: &mut TestAppContext) {
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(1), "", &[2, 6, 7, 8, 9, 10, 11]),
    );
    r.click("group-add-people");
    r.click("group-pick-0");
    assert_eq!(r.add_dialog().map(|d| d.1), Some(vec![u(3)]));
    // Heron joins through someone else: one slot is left.
    set_dms(
        &mut r,
        vec![group(Some(1), "", &[2, 3, 6, 7, 8, 9, 10, 11])],
    );
    r.click("group-pick-0");
    let picked = r.add_dialog().map(|d| d.1).unwrap_or_default();
    assert_eq!(picked.len(), 1, "one more fits: {picked:?}");
    assert!(!picked.contains(&u(3)), "heron is a member now: {picked:?}");
}

// ---- the two races ---------------------------------------------------------

/// The group closes (the viewer was removed) while a dialog about it is
/// open: the dialog and the panel go, and nothing is sent.
#[gpui::test]
fn a_group_that_closes_takes_its_panel_and_dialogs_with_it(cx: &mut TestAppContext) {
    let gone = |r: &mut Rig| {
        set_dms(r, vec![fixtures::dm(DM, "ann0", 2, "hello 0")]);
    };
    // A confirm of the owner's.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let menu = r.member_menu(2);
    r.pick(&menu, "Remove from group");
    assert!(r.drawn("group-remove-confirm"));
    gone(&mut r);
    assert!(
        !r.drawn("group-remove-confirm"),
        "the confirm went with the group"
    );
    assert!(!r.drawn("group-panel"), "so did the member panel");
    assert!(r.asked().is_empty());

    // The rename dialog, and Leave's confirm.
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    let menu = r.dm_menu(GROUP);
    r.pick(&menu, "Rename group");
    assert!(r.drawn("group-rename-confirm"));
    gone(&mut r);
    assert!(!r.drawn("group-rename-confirm") && r.rename().is_none());
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    let menu = r.dm_menu(GROUP);
    r.pick(&menu, "Leave group");
    assert!(r.drawn("dm-leave-confirm"));
    gone(&mut r);
    assert!(!r.drawn("dm-leave-confirm"));
    assert!(r.asked().is_empty());

    // The picker.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(2), "", &[2, 3]));
    r.click("group-add-people");
    r.click("group-pick-0");
    assert!(r.drawn("group-pick-confirm"));
    gone(&mut r);
    assert!(!r.drawn("group-pick-confirm") && r.add_dialog().is_none());
    assert!(r.asked().is_empty());
    // The menu of a 1:1 DM that is gone offers nothing, and a pick from an
    // old menu does nothing.
    let old = r.dm_menu(DM);
    assert_eq!(labels(&old), ["Mute conversation", "Close DM"]);
}

/// The viewer stops being the owner while the owner's confirm is open: the
/// confirm goes, an old menu entry does nothing, and nothing is sent.
#[gpui::test]
fn a_confirm_does_not_send_for_a_viewer_who_stopped_owning_the_group(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let old_menu = r.member_menu(2);
    let again = r.member_menu(3);
    r.pick(&old_menu, "Remove from group");
    assert!(r.drawn("group-remove-confirm"));
    // heron is the owner now (a `dm_channel_open` with the new owner).
    set_dms(
        &mut r,
        vec![
            group(Some(3), "", &[2, 3]),
            fixtures::dm(DM, "ann0", 2, "hello 0"),
        ],
    );
    assert!(
        !r.drawn("group-remove-confirm"),
        "no confirm for a viewer who no longer owns the group"
    );
    assert!(
        r.drawn("group-owner-3") && !r.drawn("group-owner-1"),
        "the crown moved"
    );
    assert!(
        !r.drawn("group-member-actions-2"),
        "the owner's buttons went with the role"
    );
    // A menu that was open when the role moved: its entries do nothing.
    r.pick(&old_menu, "Remove from group");
    r.pick(&again, "Make group owner");
    assert!(
        !r.drawn("group-remove-confirm") && !r.drawn("group-owner-confirm"),
        "an entry of an old menu asks nothing"
    );
    assert!(r.asked().is_empty(), "and nothing was sent");

    // The member the confirm was about leaves: the same.
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let menu = r.member_menu(3);
    r.pick(&menu, "Make group owner");
    assert!(r.drawn("group-owner-confirm"));
    set_dms(
        &mut r,
        vec![
            group(Some(1), "", &[2]),
            fixtures::dm(DM, "ann0", 2, "hello 0"),
        ],
    );
    assert!(!r.drawn("group-owner-confirm"));
    assert!(r.asked().is_empty());
}

/// The message box names a group without an "@", and says it waits while the
/// connection is gone, in the main pane and in the popup.
#[gpui::test]
fn the_message_box_names_the_group_and_waits_for_the_connection(cx: &mut TestAppContext) {
    use owncord_client::types::{AttemptId, ConnectionState};
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(None, "Crew", &[2, 3]));
    let boxes = |r: &mut Rig| {
        r.vcx.run_until_parked();
        r.vcx.read_entity(&r.shell, |s, cx| {
            [
                s.composer().placeholder(cx).to_string(),
                s.dock().read(cx).composer().placeholder(cx).to_string(),
            ]
        })
    };
    r.open_tab(0);
    assert_eq!(boxes(&mut r), ["Message Crew", "Message @ann0"]);
    let set = |r: &mut Rig, state: ConnectionState| {
        let models = r.models.clone();
        r.vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_state(session(), &state);
                cx.notify();
            });
        });
    };
    let lost = ConnectionState::Reconnecting {
        failures: 1,
        retry_at: std::time::Instant::now() + std::time::Duration::from_secs(30),
        why: None,
        can_retry_now: true,
    };
    set(&mut r, lost);
    let [main, popup] = boxes(&mut r);
    assert_ne!(main, "Message Crew");
    assert_eq!(main, popup);
    set(
        &mut r,
        ConnectionState::Connected {
            attempt: AttemptId(2),
            restart_at: None,
        },
    );
    assert_eq!(boxes(&mut r), ["Message Crew", "Message @ann0"]);
}

// ---- mark read, mute, closed elsewhere ---------------------------------

/// A DM's menu reads it while it is unread and mutes it; a muted DM leaves
/// the Direct button and the app's badge only its mentions.
#[gpui::test]
fn the_dm_menu_reads_and_mutes(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let models = r.models.clone();
    let _levels = r
        .vcx
        .update(|_, cx| owncord_viewmodel::ViewModels::follow_levels(&models, cx));
    let items = r.dm_menu(DM);
    assert_eq!(labels(&items), ["Mute conversation", "Close DM"]);
    r.vcx
        .update(|_, cx| fixtures::set_unread(&models, session(), DM, 3, 1, cx));
    let direct = |r: &mut Rig| {
        r.models
            .read_with(&r.vcx, |m, cx| m.servers.read(cx).entries()[0].direct)
    };
    assert_eq!(direct(&mut r), 3);
    let items = r.dm_menu(DM);
    assert_eq!(
        labels(&items),
        ["Mark as read", "Mute conversation", "Close DM"]
    );
    r.pick(items[1].items(), "For 1 hour");
    assert_eq!(direct(&mut r), 1, "muted: its mention only");
    let items = r.dm_menu(DM);
    assert_eq!(items[1].label(), "Unmute conversation");
    r.pick(&items, "Unmute conversation");
    assert_eq!(direct(&mut r), 3);
    r.pick(&items, "Mark as read");
    assert_eq!(r.sent.16.borrow().as_slice(), [vec![ch(DM)]]);
}

/// Edge case: a DM that is open goes away. Closed on another device or a
/// group the user was taken out of says so; closed here says nothing, also
/// after a close the server first refused.
#[gpui::test]
fn an_open_dm_that_goes_away_says_why(cx: &mut TestAppContext) {
    let mut r = open_group(cx, size(px(1280.), px(720.)), group(Some(1), "", &[2, 3]));
    let gone = |r: &mut Rig, channel: i64| {
        let models = r.models.clone();
        r.vcx.update(|_, cx| {
            models.update(cx, |m, cx| {
                let removed = DeltaKind::ChannelRemoved {
                    channel: ch(channel),
                };
                m.apply_group(DeltaGroup::new(session(), Rev(900), vec![removed]), cx);
            });
        });
        r.vcx.run_until_parked();
    };
    gone(&mut r, GROUP);
    assert_eq!(r.toasts(), ["You're no longer in this group conversation."]);

    r.nav(|n| n.open_dm_popup(ch(DM)));
    gone(&mut r, DM);
    assert_eq!(r.toasts().last().unwrap(), "This conversation was closed.");
    r.vcx.update(|_, cx| owncord_ui::toast::clear(cx));

    // Closed here: refused once, then done.
    r.nav(|n| n.open_dm_popup(ch(DM)));
    let items = r.dm_menu(DM);
    r.pick(&items, "Close DM");
    r.answer(Err(DmError::Failed));
    assert_eq!(r.toasts().len(), 1, "the refusal");
    r.vcx.update(|_, cx| owncord_ui::toast::clear(cx));
    gone(&mut r, DM);
    assert_eq!(
        r.toasts(),
        ["This conversation was closed."],
        "a refused close is not the user's: this one came from elsewhere"
    );
    r.vcx.update(|_, cx| owncord_ui::toast::clear(cx));

    r.nav(|n| n.open_dm_popup(ch(DM)));
    r.pick(&items, "Close DM");
    gone(&mut r, DM);
    r.answer(Ok(()));
    assert!(r.toasts().is_empty());
}

/// A menu that is still open when another server comes on screen does nothing
/// there: the same number is another chat.
#[gpui::test]
fn a_dm_menu_acts_on_its_own_server_only(cx: &mut TestAppContext) {
    let mut r = open_group(
        cx,
        size(px(1280.), px(720.)),
        group(Some(2), "Trip", &[2, 3]),
    );
    let other = SessionId::new(2).unwrap();
    let rows = vec![group(Some(1), "Staff", &[4, 5])];
    let models = r.models.clone();
    (r.vcx).update(|_, cx| fixtures::set_dms(&models, other, rows, cx));
    let menu = r.dm_menu(GROUP);
    let go = |r: &mut Rig, to| {
        let navigator = r.vcx.read(|cx| r.models.read(cx).navigator.clone());
        r.vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                n.open_server(to);
                cx.notify();
            });
        });
        r.vcx.run_until_parked();
    };
    go(&mut r, other);
    r.pick(&menu, "Leave group");
    assert!(!r.drawn("dm-leave-confirm"));
    r.pick(&menu, "Rename group");
    assert_eq!(r.rename(), None);
    assert!(r.asked().is_empty());

    go(&mut r, session());
    r.pick(&menu, "Leave group");
    assert!(r.drawn("dm-leave-confirm"));
}
