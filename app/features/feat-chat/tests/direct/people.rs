//! The Direct panel's People tab and its remembered tab (UI-12).

use gpui::{TestAppContext, px, size};
use owncord_client::types::{UserId, UserStatus};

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

fn people(r: &mut Rig) -> Option<(usize, usize, Vec<String>)> {
    r.shell
        .read_with(&r.vcx, |s, cx| s.dock().read(cx).people_view(cx))
}

/// The People tab lists the members but the viewer; "Online" (the default)
/// and "All" carry their counts; the search filters by name; "Message"
/// asks the client to open the DM with that person.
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
        Some((2, 4, vec!["fox".to_owned(), "otter".to_owned()]))
    );
    assert!(r.drawn("dm-person-0") && r.drawn("dm-person-1") && !r.drawn("dm-person-2"));

    r.click("dm-people-all");
    assert_eq!(people(&mut r).map(|p| p.2.len()), Some(4));
    assert!(r.drawn("dm-person-3"));

    // The search box, by name.
    r.click("dm-people-search");
    r.vcx.simulate_input("OT");
    assert_eq!(people(&mut r), Some((2, 4, vec!["otter".to_owned()])));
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
    assert_eq!(r.sent.14.borrow().as_slice(), [UserId::new(5).unwrap()]);
    assert_eq!(r.sent.2.borrow().len(), 1);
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
