//! The Direct panel with long lists: only the rows in view are built, and
//! the wheel and the keyboard reach all of them.

use std::sync::Arc;

use feat_chat::Dismissal;
use gpui::{ScrollDelta, ScrollEvent, TestAppContext, point, px, size};
use owncord_client::types::{DeltaKind, MemberRow, PresenceRow, RequestRow, UserId, UserStatus};
use owncord_viewmodel::fixtures;

use super::chats::apply;
use super::{DM, Rig, ch, open, session};

/// How many of the rows `name-0`, `name-1`, ... are built.
fn built(r: &mut Rig, name: &str) -> usize {
    let row = |n: i32| -> &'static str { format!("{name}-{n}").leak() };
    (0..200).filter(|n| r.drawn(row(*n))).count()
}

fn wheel(r: &mut Rig, times: usize) {
    let position = r.bounds("direct-panel").center();
    for _ in 0..times {
        r.vcx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(-150.))),
            ..ScrollEvent::default()
        });
        r.vcx.run_until_parked();
    }
}

#[gpui::test]
fn a_hundred_chats_build_the_rows_in_view(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 100);
    r.click("direct-button");
    let rows = built(&mut r, "direct-row");
    assert!((5..20).contains(&rows), "{rows}");
    wheel(&mut r, 40);
    assert!(r.drawn("direct-row-99") && !r.drawn("direct-row-0"));

    // Tab goes to the list, which scrolls back to its first row.
    r.click("direct-search");
    r.vcx.simulate_keystrokes("tab");
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-row-0"));
    r.vcx.simulate_keystrokes("end");
    r.vcx.run_until_parked();
    assert!(r.drawn("direct-row-99") && !r.drawn("direct-row-0"));
    r.vcx.simulate_keystrokes("enter");
    let keystroke = gpui::Keystroke::parse("enter").unwrap();
    r.vcx.simulate_event(gpui::KeyUpEvent { keystroke });
    r.vcx.run_until_parked();
    assert_eq!(r.open_dm(), Some(ch(DM)), "the oldest one");
}

/// The members are gone through when something about them changes, not at
/// each draw.
#[gpui::test]
fn the_people_tab_keeps_its_list_between_draws(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let user = |n| UserId::new(n).unwrap();
    let member = |n: i64| DeltaKind::MemberChanged {
        row: Arc::new(MemberRow::new(user(n), &format!("raider{n}"))),
    };
    apply(&mut r, 50, (100..400).map(member).collect());
    r.click("direct-button");
    r.click("dm-tab-people");
    r.click("dm-people-all");
    let reads = |r: &mut Rig| (r.shell).read_with(&r.vcx, |s, cx| s.dock().read(cx).people_reads());
    let before = reads(&mut r);
    wheel(&mut r, 3);
    r.click("dm-people-search");
    r.vcx.simulate_input("raider399");
    assert_eq!(built(&mut r, "dm-person"), 1);
    assert_eq!(reads(&mut r), before);

    let mut presence = PresenceRow::new(UserStatus::Online);
    presence.custom_status = Some("brb".into());
    let presence = DeltaKind::PresenceChanged {
        user: user(399),
        presence: Arc::new(presence),
    };
    apply(&mut r, 51, vec![presence]);
    assert_eq!(reads(&mut r), before + 1);
    r.click("dm-people-online");
    assert_eq!(built(&mut r, "dm-person"), 1, "the one who came online");
    assert_eq!(reads(&mut r), before + 1);
}

#[gpui::test]
fn many_requests_build_the_rows_in_view(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    let request = |n: i64| -> Arc<RequestRow> {
        fixtures::request(n, 500 + n, 1000 + n, &format!("sender{n}"), Some("hi"))
    };
    let models = r.models.clone();
    let rows = (1..61).map(request).collect();
    (r.vcx).update(|_, cx| fixtures::set_requests(&models, session(), rows, cx));
    r.click("direct-button");
    r.click("dm-tab-requests");
    let rows = built(&mut r, "request-row");
    assert!((2..15).contains(&rows), "{rows}");
    wheel(&mut r, 60);
    assert!(!r.drawn("request-row-0"));
    r.click("request-ignore-59");
    let (_, id, how) = *r.sent.7.borrow().last().unwrap();
    assert_eq!((id.get(), how), (60, Some(Dismissal::Ignore)));

    // Opened again, the tab starts at its first row.
    r.click("dm-tab-chats");
    r.click("dm-tab-requests");
    assert!(r.drawn("request-row-0"));
}
