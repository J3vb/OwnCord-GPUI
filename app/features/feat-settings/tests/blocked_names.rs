//! Privacy & safety: who is on the blocked list.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::sync::Arc;

use common::{open, open_tab, session};
use gpui::TestAppContext;
use owncord_client::types::{
    ChannelId, DeltaGroup, DeltaKind, DmPeer, DmRow, Rev, UserId, UserStatus, rich_of,
};
use owncord_viewmodel::SettingsTab;

/// Edge case: two blocked people left the server. The one there is a direct
/// message with is still named; the other is not known here.
#[gpui::test]
fn who_left_is_named_from_the_direct_messages(cx: &mut TestAppContext) {
    let (view, fake, mut vcx, models) = open(cx);
    let id = |id: i64| UserId::new(id).unwrap();
    *fake.blocked.borrow_mut() = vec![id(77), id(78), id(79)];
    let peer = |user: i64, username: &str, display_name: &str| DmPeer {
        id: id(user),
        username: Arc::from(username),
        display_name: Arc::from(display_name),
        avatar: Arc::from(""),
        status: UserStatus::Offline,
    };
    let dm = Arc::new(DmRow {
        id: ChannelId::new(50).unwrap(),
        name: Arc::from("Trip"),
        is_group: true,
        peers: Arc::from([peer(77, "red_fox", "Red"), peer(78, "ann", "")]),
        owner: None,
        icon: Arc::from(""),
        last_message: None,
        preview: rich_of(""),
        last_author: None,
        last_at: Arc::from(""),
    });
    vcx.update(|_, cx| {
        let kind = DeltaKind::DmsChanged {
            dms: Arc::from([dm]),
        };
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(50), vec![kind]), cx);
        });
    });
    open_tab(&mut vcx, &models, SettingsTab::PrivacySafety);
    let names = vcx.update(|_, cx| view.read(cx).blocked_names(cx));
    assert_eq!(names[0], ("Red".into(), Some("@red_fox".into())));
    assert_eq!(names[1], ("ann".into(), None));
    assert_eq!(names[2], ("Unknown user".into(), None));
}
