//! The Direct panel's People tab and its remembered tab (UI-12).

use gpui::{TestAppContext, px, size};
use owncord_client::types::{UserId, UserStatus};
use owncord_viewmodel::fixtures;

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

fn people(r: &mut Rig) -> Option<([usize; 2], Vec<String>)> {
    r.shell
        .read_with(&r.vcx, |s, cx| s.dock().read(cx).people_view(cx))
}

/// The People tab lists the members but the viewer; "Online" (the default)
/// and "All" carry their counts; the search filters by name; a row's button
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
        Some(([2, 4], vec!["fox".to_owned(), "otter".to_owned()]))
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
        Some(([2, 4], vec!["otter".to_owned()]))
    );
    assert!(r.drawn("dm-person-0") && !r.drawn("dm-person-1"));
    // The button on otter: the client is asked, and a press in the panel
    // does not close it.
    r.click("dm-person-message-0");
    assert_eq!(
        r.sent.2.borrow().as_slice(),
        [(session(), UserId::new(5).unwrap())]
    );
    assert!(r.drawn("direct-panel"));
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

/// Somebody the viewer blocked is not listed and not counted.
#[gpui::test]
fn a_blocked_person_is_not_listed(cx: &mut TestAppContext) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    r.click("direct-button");
    r.click("dm-tab-people");
    r.click("dm-people-all");
    assert_eq!(people(&mut r).unwrap().0, [4, 4]);
    let users = std::sync::Arc::from([UserId::new(5).unwrap()]);
    let kinds = vec![DeltaKind::BlocksChanged { users }];
    r.apply(DeltaGroup::new(session(), Rev(60), kinds));
    let (counts, names) = people(&mut r).unwrap();
    assert_eq!(counts, [3, 3]);
    assert!(!names.contains(&"otter".to_owned()));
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
    // The button of that person comes next.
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
