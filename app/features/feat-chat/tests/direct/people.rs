//! The Direct panel's People tab and its remembered tab (UI-12).

use gpui::{AppContext as _, TestAppContext, px, size};
use owncord_client::types::{UserId, UserStatus};
use owncord_viewmodel::{VoiceParticipant, fixtures};

use super::{Rig, open, session};

/// Replaces the presence of members of the sample (owl 1, fox 2, heron 3,
/// lynx 4, otter 5).
fn presence(r: &mut Rig, rev: u64, changes: &[(i64, UserStatus, Option<&str>)]) {
    use owncord_client::types::{DeltaGroup, DeltaKind, PresenceRow, Rev};
    let kinds = changes
        .iter()
        .map(|(user, status, custom)| {
            let mut row = PresenceRow::new(*status);
            row.custom_status = custom.map(std::sync::Arc::from);
            DeltaKind::PresenceChanged {
                user: UserId::new(*user).unwrap(),
                presence: std::sync::Arc::new(row),
            }
        })
        .collect();
    r.vcx.update(|_, cx| {
        r.models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(rev), kinds), cx);
        });
    });
    r.vcx.run_until_parked();
}

fn people(r: &mut Rig) -> Option<([usize; 4], Vec<String>)> {
    r.shell
        .read_with(&r.vcx, |s, cx| s.dock().read(cx).people_view(cx))
}

/// The People tab lists the members but the viewer; "Online" (the default)
/// and "All" carry their counts; the search filters by name; "Message"
/// or a click on the row asks the client to open the DM with that person.
#[gpui::test]
fn the_people_tab_lists_filters_and_messages(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    presence(
        &mut r,
        50,
        &[
            (3, UserStatus::Offline, None),
            (4, UserStatus::Offline, None),
            (2, UserStatus::Idle, Some("brb")),
        ],
    );
    r.click("direct-button");
    assert!(r.drawn("direct-row-0"), "Chats is the first tab");
    r.click("dm-tab-people");
    assert!(r.drawn("dm-people") && !r.drawn("direct-row-0"));
    // Not the viewer (owl); online: fox (away) and otter.
    assert_eq!(
        people(&mut r),
        Some(([2, 4, 2, 0], vec!["fox".to_owned(), "otter".to_owned()]))
    );
    assert!(r.drawn("dm-person-0") && r.drawn("dm-person-1") && !r.drawn("dm-person-2"));

    r.click("dm-people-all");
    assert_eq!(people(&mut r).map(|p| p.1.len()), Some(4));
    assert!(r.drawn("dm-person-3"));

    // The search box, by name.
    r.click("dm-people-search");
    r.vcx.simulate_input("OT");
    assert_eq!(
        people(&mut r),
        Some(([2, 4, 2, 0], vec!["otter".to_owned()]))
    );
    assert!(r.drawn("dm-person-0") && !r.drawn("dm-person-1"));
    // "Message" on otter: the client is asked, and a press in the panel
    // does not close it.
    r.click("dm-person-message-0");
    assert_eq!(
        r.sent.2.borrow().as_slice(),
        [(session(), UserId::new(5).unwrap())]
    );
    assert!(r.drawn("direct-panel"));
    // The call button asks for a call, without another "Message".
    r.click("dm-person-call-0");
    assert_eq!(r.sent.19.borrow().as_slice(), [UserId::new(5).unwrap()]);
    assert_eq!(r.sent.2.borrow().len(), 1);
    r.click("dm-person-0");
    assert_eq!(r.sent.2.borrow().len(), 2, "the row asks the same");
    r.click("dm-people-search");
    r.vcx.simulate_input("zzz");
    assert!(r.drawn("dm-people-empty"));
}

/// The tab last chosen is kept while the app runs: closing and opening the
/// panel again shows it.
#[gpui::test]
fn the_panel_remembers_its_tab(cx: &mut TestAppContext) {
    use owncord_viewmodel::DirectTab;
    let mut r = open(cx, size(px(1280.), px(720.)), 2);
    r.click("direct-button");
    r.click("dm-tab-people");
    assert_eq!(r.nav(|n| n.direct_tab()), DirectTab::People);
    r.click("direct-button");
    assert!(!r.drawn("direct-panel"));
    r.click("direct-button");
    assert!(r.drawn("dm-people"), "People is still the tab");
    assert!(!r.drawn("direct-row-0"));
    r.click("dm-tab-chats");
    assert!(r.drawn("direct-row-0") && !r.drawn("dm-people"));
    r.click("direct-button");
    r.click("direct-button");
    assert!(r.drawn("direct-row-0"), "and Chats again");
}

/// Puts people in voice channels: `(channel, users)`.
fn in_voice(r: &mut Rig, rooms: &[(i64, &[i64])]) {
    let rooms = rooms
        .iter()
        .map(|(channel, users)| {
            let people = users
                .iter()
                .map(|n| VoiceParticipant {
                    user: UserId::new(*n).unwrap(),
                    name: "x".into(),
                    speaking: false,
                    silence: None,
                    shield: None,
                    camera: false,
                    live: false,
                    music: false,
                    heard: false,
                    doing: None,
                })
                .collect();
            (super::ch(*channel), people)
        })
        .collect();
    let tree = r.vcx.read_entity(&r.models, |m, _| m.shown_tree().clone());
    r.vcx.update(|_, cx| {
        tree.update(cx, |t, cx| {
            t.set_voice(rooms);
            cx.notify();
        });
    });
    r.vcx.run_until_parked();
}

/// "In voice" and "Playing" list only those; "Join" joins the channel the
/// person is in and opens no chat, and is not there for the channel the
/// viewer is in.
#[gpui::test]
fn join_goes_to_the_persons_voice_channel(cx: &mut TestAppContext) {
    const GAME_ROOM: i64 = 11;
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    // Owl, the viewer, sits in Lounge with fox; heron is in the game room.
    in_voice(&mut r, &[(fixtures::LOUNGE, &[1, 2]), (GAME_ROOM, &[3])]);
    r.click("direct-button");
    r.click("dm-tab-people");
    r.click("dm-people-voice");
    assert_eq!(
        people(&mut r),
        Some(([4, 4, 2, 0], vec!["fox".to_owned(), "heron".to_owned()]))
    );
    assert!(r.drawn("dm-person-voice-0") && r.drawn("dm-person-voice-1"));
    assert!(!r.drawn("dm-person-join-0"), "the viewer is there");
    r.click("dm-person-join-1");
    assert_eq!(*r.sent.12.borrow(), [super::ch(GAME_ROOM)]);
    assert!(r.sent.2.borrow().is_empty(), "no chat was asked for");

    // Heron leaves: the row goes, and so does the button.
    in_voice(&mut r, &[(fixtures::LOUNGE, &[1, 2])]);
    assert_eq!(people(&mut r).unwrap().1, ["fox"]);
    assert!(!r.drawn("dm-person-join-1"));
    r.click("dm-people-playing");
    assert!(r.drawn("dm-people-empty"));
}

/// There is no "Join" for a room that takes nobody more.
#[gpui::test]
fn a_full_room_has_no_join(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    in_voice(&mut r, &[(fixtures::LOUNGE, &[2, 3])]);
    r.click("direct-button");
    r.click("dm-tab-people");
    r.click("dm-people-voice");
    assert!(r.drawn("dm-person-join-0"));
    let full = (fixtures::channels().iter())
        .map(|c| {
            let mut c = (**c).clone();
            c.voice.max_users = 2;
            std::sync::Arc::new(c)
        })
        .collect();
    let kinds = vec![DeltaKind::ChannelTreeChanged { channels: full }];
    r.apply(DeltaGroup::new(session(), Rev(60), kinds));
    in_voice(&mut r, &[(fixtures::LOUNGE, &[2, 3])]);
    assert!(r.drawn("dm-person-voice-0") && !r.drawn("dm-person-join-0"));
}

/// Before the members came the tab shows grey rows, not that nobody is there.
#[gpui::test]
fn the_people_tab_waits_for_the_members(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let members = std::sync::Arc::from([]);
    let kinds = vec![DeltaKind::MembersSnapshot { members }];
    r.apply(DeltaGroup::new(session(), Rev(60), kinds));
    r.click("direct-button");
    r.click("dm-tab-people");
    assert!(r.drawn("dm-people") && r.drawn("member-skeleton"));
    assert!(!r.drawn("dm-people-empty"));
}

/// The people are one stop for Tab, with the buttons of that row after it.
/// The keys reach those the list does not draw yet.
#[gpui::test]
fn the_keys_reach_everybody_of_the_people_tab(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.vcx
        .update(|_, cx| fixtures::crowd(&r.models, session(), 60, 0, cx));
    r.vcx.run_until_parked();
    r.click("direct-button");
    r.click("dm-tab-people");
    r.click("dm-people-all");
    let count = people(&mut r).unwrap().1.len();
    assert!(count > 40 && !r.drawn("dm-person-40"));
    let asked = |r: &Rig| r.sent.2.borrow().last().map(|(_, user)| user.get());

    r.click("dm-people-search");
    r.press("tab enter");
    let first = asked(&r).unwrap();
    r.press("end enter");
    let last = asked(&r).unwrap();
    assert_ne!(last, first);
    r.press("down enter up enter");
    let before = asked(&r).unwrap();
    assert_ne!(before, last);
    r.press("home enter");
    assert_eq!(asked(&r), Some(first));
    // The call button of that person comes next, then Message.
    r.press("tab enter");
    assert_eq!(r.sent.19.borrow().last().map(|u| u.get()), Some(first));
    let asks = r.sent.2.borrow().len();
    r.press("tab enter");
    assert_eq!(r.sent.2.borrow().len(), asks + 1);
    assert_eq!(asked(&r), Some(first));
}

/// The list is kept between draws; what it says of a server is covered from
/// the moment streamer mode goes on.
#[gpui::test]
fn an_invite_in_a_status_hides_its_server_while_streaming(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let invite = "owncord://invite/abc?host=chat.example.org";
    let away = |id| (id, UserStatus::Offline, None);
    let all = [
        (2, UserStatus::Idle, Some(invite)),
        away(3),
        away(4),
        away(5),
    ];
    presence(&mut r, 50, &all);
    r.click("direct-button");
    r.click("dm-tab-people");
    let says =
        |r: &mut Rig| (r.shell).read_with(&r.vcx, |s, cx| s.dock().read(cx).people_lines(cx));
    assert_eq!(says(&mut r), [invite]);
    r.vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    r.vcx.run_until_parked();
    assert_eq!(says(&mut r), ["Join with an invite link"]);
}
