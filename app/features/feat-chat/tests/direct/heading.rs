//! The two lines above a DM's messages (UI-54), in the main pane and in the
//! popup.

use std::sync::Arc;

use feat_chat::DmAction;
use gpui::{TestAppContext, px, size};
use owncord_client::types::{DeltaKind, GameActivity, PresenceRow, UserId, UserStatus};
use owncord_viewmodel::fixtures;

use super::chats::{apply, rows};
use super::{DM, Rig, ch, open_rows, session};

const GROUP: i64 = 200;

fn heading(r: &Rig) -> Option<(String, String)> {
    r.shell.read_with(&r.vcx, |s, cx| s.dm_heading_text(cx))
}

fn open(cx: &mut TestAppContext, channel: i64) -> Rig {
    let mut r = open_rows(cx, size(px(1280.), px(720.)), rows());
    r.nav(|n| n.open_channel(session(), ch(channel)));
    r.vcx.run_until_parked();
    r
}

fn lines(name: &str, below: &str) -> Option<(String, String)> {
    Some((name.to_owned(), below.to_owned()))
}

/// The status line follows the person's presence, their game left out; a
/// channel has none.
#[gpui::test]
fn a_dm_shows_the_presence(cx: &mut TestAppContext) {
    let mut r = open(cx, DM);
    assert_eq!(heading(&r), lines("Annie Vale", "Online"));
    let mut playing = PresenceRow::new(UserStatus::Dnd);
    playing.activity = GameActivity::new("Factorio", 0);
    let presence = |p: PresenceRow| DeltaKind::PresenceChanged {
        user: UserId::new(2).unwrap(),
        presence: Arc::new(p),
    };
    apply(&mut r, 50, vec![presence(playing)]);
    assert_eq!(heading(&r), lines("Annie Vale", "Do Not Disturb"));
    apply(
        &mut r,
        51,
        vec![presence(PresenceRow::new(UserStatus::Offline))],
    );
    assert_eq!(heading(&r), lines("Annie Vale", "Offline"));

    r.nav(|n| n.open_channel(session(), ch(1)));
    r.vcx.run_until_parked();
    assert_eq!(heading(&r), None);
    assert!(r.drawn("main-title"));
}

/// A group lists its people, the viewer first, and a click on its name
/// renames it, in both places; a click on a person's name does nothing.
#[gpui::test]
fn a_group_lists_its_people_and_its_name_renames_it(cx: &mut TestAppContext) {
    let mut r = open(cx, GROUP);
    assert_eq!(heading(&r), lines("Trip", "3 members: You, fox, heron"));
    r.click("main-title");
    assert!(r.rename().is_some());
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    assert!(r.rename().is_none());

    r.nav(|n| {
        n.open_channel(session(), ch(1));
        n.open_dm_popup(ch(GROUP));
    });
    r.vcx.run_until_parked();
    assert!(r.drawn("dm-popup-title"));
    assert!(!r.drawn("dm-popup-title-below"));
    assert!(!r.drawn("dm-popup-call"));
    r.click("dm-popup-title");
    assert!(r.rename().is_some());
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();

    r.nav(|n| n.open_dm_popup(ch(DM)));
    r.vcx.run_until_parked();
    r.click("dm-popup-title");
    assert!(r.rename().is_none());
    assert_eq!(r.asked(), Vec::<DmAction>::new());
}

/// Edge case: everybody but the user has left the group.
#[gpui::test]
fn a_group_of_one_counts_one_member(cx: &mut TestAppContext) {
    let alone = vec![fixtures::group(GROUP, "Trip", Some(1), &[], "bye")];
    let mut r = open_rows(cx, size(px(1280.), px(720.)), alone);
    r.nav(|n| n.open_channel(session(), ch(GROUP)));
    r.vcx.run_until_parked();
    assert_eq!(heading(&r), lines("Trip", "1 member: You"));
}

/// The header of a direct message has the button for the column beside it,
/// and none for the channel's media.
#[gpui::test]
fn the_header_offers_the_profile_or_the_members(cx: &mut TestAppContext) {
    let mut r = open(cx, GROUP);
    assert!(r.drawn("dm-members"));
    assert!(r.drawn("main-video-call"));
    assert!(!r.drawn("dm-profile"));
    assert!(!r.drawn("toggle-media"));
    r.nav(|n| n.open_channel(session(), ch(1)));
    r.vcx.run_until_parked();
    assert!(!r.drawn("dm-members"));
    assert!(r.drawn("toggle-media"));
}

/// The camera button of the header asks for a call with video.
#[gpui::test]
fn the_header_starts_a_video_call(cx: &mut TestAppContext) {
    let mut r = open(cx, DM);
    r.click("main-video-call");
    assert_eq!(*r.sent.20.borrow(), vec![ch(DM)]);
}
