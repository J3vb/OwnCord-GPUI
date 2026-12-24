//! People: notes and blocks, direct messages and their groups, and the
//! user's own status.

use std::cell::RefCell;
use std::rc::Rc;

use feat_chat::{Dismissal, DmAction};
use gpui::{App, AppContext as _, TestAppContext};
use owncord_client::settings::{SettingValue, registry};
use owncord_client::types::{DmRequestId, PresenceChange, UserStatus};
use owncord_client::{DmError, SettingGroup};
use owncord_services::Person;
use owncord_ui::OverlayHost;
use owncord_viewmodel::Right;
use serde_json::json;

use crate::rig::{ME, Rig, grant, uid};

impl Rig {
    /// What `act` hands its callback.
    #[track_caller]
    fn done<T: 'static>(
        &self,
        act: impl FnOnce(Box<dyn FnOnce(Result<T, DmError>, &mut App)>, &mut App),
    ) -> T {
        let got = Rc::new(RefCell::new(None));
        let put = Rc::clone(&got);
        self.cx
            .update(|cx| act(Box::new(move |r, _| *put.borrow_mut() = Some(r)), cx));
        self.wait("the answer", || got.borrow().is_some());
        got.take().unwrap().unwrap()
    }

    fn popup(&self) -> Option<i64> {
        self.cx
            .read(|cx| self.models.read(cx).navigator.read(cx).open_dm())
            .map(|c| c.get())
    }
}

#[gpui::test]
fn a_note_and_a_block_are_about_that_person(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let people = &rig.people;
    let who = Person {
        session: rig.here,
        user: uid(3),
    };
    let saved = rig.answer(|cx| people.set_note(who, "plays chess".into(), cx));
    assert_eq!(saved.as_deref(), Ok("plays chess"));
    assert_eq!(rig.server.stored_note(3), "plays chess");
    let read = rig.answer(|cx| people.note(who, cx));
    assert_eq!(read.as_deref(), Ok("plays chess"));

    assert_eq!(rig.answer(|cx| people.set_blocked(who, true, cx)), Ok(()));
    assert_eq!(rig.server.blocked(), [uid(3)]);
    assert_eq!(rig.answer(|cx| people.set_blocked(who, false, cx)), Ok(()));
    assert!(rig.server.blocked().is_empty());
}

/// A person's card opens their DM, or calls them in it.
#[gpui::test]
fn a_person_is_written_to_or_called(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, call, people, here) = (&rig.chat, &rig.call, &rig.people, rig.here);
    let who = |id| Person {
        session: here,
        user: uid(id),
    };
    let opened = |what: &str, before: Option<i64>| {
        rig.wait(what, || rig.popup().is_some_and(|dm| Some(dm) != before));
        rig.popup()
    };
    rig.cx.update(|cx| chat.open_dm(here, uid(2), cx));
    let two = opened("the DM", None);
    rig.cx.update(|cx| people.message(who(3), cx));
    let three = opened("the DM of the next person", two);
    rig.cx.update(|cx| call.open_dm(here, uid(2), cx));
    assert_eq!(opened("the first DM again", three), two);

    let room = json!({"channel_id": three.unwrap()});
    rig.sends("voice_join", &room, |cx| chat.call_person(here, uid(3), cx));
    rig.held();
    rig.sends("voice_leave", &json!({}), |cx| chat.leave_voice(here, cx));
    let room = json!({"channel_id": two.unwrap()});
    rig.sends("voice_join", &room, |cx| people.call(who(2), cx));
}

/// Two DMs' and a group's own actions, each with its channel and user.
#[gpui::test]
fn a_group_is_made_and_changed(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, server, here) = (&rig.chat, &rig.server, rig.here);
    let group = rig.done(|done, cx| {
        chat.create_group_dm(here, vec![uid(2), uid(3)], "chess".into(), done, cx);
    });
    let id = group.get();
    let mut members = server.group_members(id).unwrap();
    members.sort_unstable();
    assert_eq!(members, [2, 3, ME]);
    assert_eq!(server.group_name(id).as_deref(), Some("chess"));

    let act = |action: DmAction| rig.done(|done, cx| chat.dm_action(here, action, done, cx));
    act(DmAction::Rename {
        channel: group,
        name: "go".into(),
    });
    assert_eq!(server.group_name(id).as_deref(), Some("go"));
    act(DmAction::AddMembers {
        channel: group,
        users: vec![uid(4)],
    });
    act(DmAction::RemoveMember {
        channel: group,
        user: uid(3),
    });
    let mut members = server.group_members(id).unwrap();
    members.sort_unstable();
    assert_eq!(members, [2, 4, ME]);
    act(DmAction::TransferOwner {
        channel: group,
        user: uid(4),
    });
    assert_eq!(server.group_owner(id), Some(4));
    act(DmAction::Close { channel: group });
    assert!(!server.group_members(id).unwrap().contains(&ME));
}

#[gpui::test]
fn a_request_is_accepted_or_turned_away(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, server, here) = (&rig.chat, &rig.server, rig.here);
    let ask = |sender| {
        let id = server.add_dm_request(ME, sender, "hello");
        let request = DmRequestId::new(id).unwrap();
        rig.wait("the request", || {
            let requests = rig.cx.read(|cx| rig.models.read(cx).requests.clone());
            rig.cx
                .read(|cx| requests.read(cx).get(here, request).is_some())
        });
        (id, request)
    };
    let reads = server.request_reads();
    rig.cx.update(|cx| chat.read_requests(here, cx));
    rig.wait("the list", || server.request_reads() > reads);

    let (id, request) = ask(2);
    let dm = rig.done(|done, cx| chat.accept_request(here, request, done, cx));
    assert_eq!(server.dm_request_state(id), Some("accepted"));
    assert_eq!(server.dm_request_channel(id), Some(dm.get()));
    for (sender, how, call) in [
        (3, Dismissal::Ignore, "ignore"),
        (4, Dismissal::Delete, "delete"),
        (5, Dismissal::Block, "block"),
    ] {
        let (id, request) = ask(sender);
        rig.done(|done, cx| chat.dismiss_request(here, request, how, done, cx));
        assert_eq!(server.request_calls().last(), Some(&format!("{call} {id}")));
    }
    assert_eq!(server.blocked(), [uid(5)]);
}

#[gpui::test]
fn a_chosen_status_is_sent(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let change = PresenceChange {
        status: Some(UserStatus::Dnd),
        custom_status: Some("out".into()),
        ..PresenceChange::default()
    };
    rig.sends(
        "presence_update",
        &json!({"status": "dnd", "custom_status": "out"}),
        |cx| rig.chat.set_presence(rig.here, change, cx),
    );
}

/// The menu about a member has what the user's own rights allow.
#[gpui::test]
fn a_members_menu_follows_the_users_rights(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    for (rights, menu, roles) in [
        (
            Right::KICK_MEMBERS,
            &["Report", "Sign out everywhere"][..],
            0,
        ),
        (Right::BAN_MEMBERS, &["Report", "Ban"], 0),
        (Right::MANAGE_ROLES, &["Report"], 1),
    ] {
        let rig = Rig::new(cx, |s| grant(s, rights));
        let who = Person {
            session: rig.here,
            user: uid(3),
        };
        let menu_now = || {
            rig.cx.update(|cx| {
                let overlay = cx.new(OverlayHost::new);
                let items = rig.people.moderate(who, &overlay, cx);
                let labels: Vec<_> = items.iter().map(|i| i.label().to_owned()).collect();
                (labels, rig.people.roles(who, cx).len())
            })
        };
        rig.wait("the members", || !menu_now().0.is_empty());
        let (labels, given) = menu_now();
        assert_eq!(labels, menu);
        assert_eq!(given, roles);
    }
}

#[gpui::test]
fn ids_are_offered_in_developer_mode(cx: &mut TestAppContext) {
    let rig = Rig::new(cx, |_| {});
    let (chat, people) = (&rig.chat, &rig.people);
    assert!(!chat.developer_mode() && !people.developer_mode());
    let store = rig.client.settings();
    let on = SettingValue::Bool(true);
    store.set(registry::DEVELOPER_MODE, on).unwrap();
    assert!(
        store
            .group(SettingGroup::App)
            .bool(registry::DEVELOPER_MODE)
    );
    assert!(chat.developer_mode() && people.developer_mode());
}
