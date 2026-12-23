//! People's own pictures in the places that list them.

use super::*;
use owncord_client::types::{DeltaKind, MemberRow, UserId};

/// The member `n` of the sample, `name`, whose picture is `avatar`.
fn member(n: i64, name: &str, avatar: Option<&str>) -> DeltaKind {
    let mut row = MemberRow::new(UserId::new(n).unwrap(), name);
    row.avatar = avatar.map(Arc::from);
    DeltaKind::MemberChanged { row: Arc::new(row) }
}

fn asked(pics: &Pics) -> Vec<String> {
    pics.paths.lock().unwrap().clone()
}

/// Lets loads and frames that are on their way arrive.
#[expect(
    clippy::disallowed_methods,
    reason = "pictures load on real runtime threads, outside the test clock"
)]
pub(super) fn settle(vcx: &mut VisualTestContext) {
    for _ in 0..20 {
        vcx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A member's picture shows beside their messages, in the member list and
/// in the voice room they are in, from the server's small still; without
/// one, and once they take it off, their letter does.
#[gpui::test]
fn a_member_picture_shows_wherever_they_are_listed(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "look", &[], 0);
    assert!(vcx.debug_bounds("avatar-member-2").is_none(), "no picture");
    apply(
        &models,
        &mut vcx,
        90,
        member(2, "fox", Some("/api/v1/files/face2")),
    );
    for place in [
        "avatar-member-2",
        "avatar-message-13",
        "avatar-participant-2",
    ] {
        assert!(drawn_soon(&mut vcx, place), "{place}");
    }
    assert!(vcx.debug_bounds("avatar-member-3").is_none(), "nobody else");
    let paths = asked(&pics);
    assert!(
        paths
            .iter()
            .all(|p| p.starts_with("/api/v1/files/face2/thumb?size=")),
        "{paths:?}"
    );

    apply(&models, &mut vcx, 91, member(2, "fox", None));
    assert!(vcx.debug_bounds("avatar-member-2").is_none());
    assert!(vcx.debug_bounds("avatar-message-13").is_none());
}

/// The person of a DM is known by the DM alone: they may be no member of
/// what this server shows.
#[gpui::test]
fn a_dm_shows_the_picture_of_its_person(cx: &mut TestAppContext) {
    let (_, mut vcx, models, _, _) = with_pictures(cx, "look", &[], 0);
    let mut row = (*fixtures::dm(100, "ann", 77, "hello")).clone();
    let mut peer = row.peers[0].clone();
    peer.avatar = Arc::from("/api/v1/files/face77");
    row.peers = vec![peer].into();
    vcx.update(|_, cx| {
        fixtures::set_dms(&models, session(), vec![Arc::new(row)], cx);
        models.update(cx, |m, cx| {
            m.navigator.update(cx, |n, cx| {
                n.open_dm_popup(ch(100));
                cx.notify();
            });
        });
    });
    assert!(drawn_soon(&mut vcx, "avatar-dm-tab-100"));
}

/// A picture on another site is asked for only where the user lets such
/// content load.
#[gpui::test]
fn a_picture_of_another_site_waits_for_consent(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "look", &[], 0);
    let site = Some("https://pics.example/fox.png");
    apply(&models, &mut vcx, 90, member(2, "fox", site));
    settle(&mut vcx);
    assert!(vcx.debug_bounds("avatar-member-2").is_none());
    pics.outside
        .store(true, std::sync::atomic::Ordering::SeqCst);
    vcx.update(|_, cx| {
        use owncord_client::ExternalChoice::Auto;
        owncord_services::ExternalContent::choose("chat.example:8443", Auto, cx);
    });
    assert!(drawn_soon(&mut vcx, "avatar-member-2"));
    assert_eq!(pics.fetched(), 0, "never from the server");
}

/// A moving picture stands still until the pointer is on its row; then, and
/// not before, its file is loaded.
#[gpui::test]
fn a_moving_picture_plays_while_its_row_is_hovered(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "look", &["gif0"], 0);
    let face = Some("/api/v1/files/face2");
    apply(&models, &mut vcx, 90, member(2, "fox", face));
    assert!(drawn_soon(&mut vcx, "avatar-member-2"));
    settle(&mut vcx);
    let whole = "/api/v1/files/face2".to_owned();
    assert!(!asked(&pics).contains(&whole));
    hover(&mut vcx, "avatar-member-2");
    settle(&mut vcx);
    assert!(asked(&pics).contains(&whole));
    assert!(vcx.debug_bounds("avatar-member-2").is_some());
    vcx.simulate_mouse_move(gpui::point(px(2.), px(2.)), None, gpui::Modifiers::none());
    settle(&mut vcx);
    assert!(vcx.debug_bounds("avatar-member-2").is_some(), "the still");
}

/// Reduced motion: hovering plays nothing.
#[gpui::test]
fn reduced_motion_keeps_a_moving_picture_still(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "look", &["gif0"], 0);
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    let face = Some("/api/v1/files/face2");
    apply(&models, &mut vcx, 90, member(2, "fox", face));
    assert!(drawn_soon(&mut vcx, "avatar-member-2"));
    hover(&mut vcx, "avatar-member-2");
    settle(&mut vcx);
    assert!(!asked(&pics).contains(&"/api/v1/files/face2".to_owned()));
}

/// Edge case: somebody changes their picture while the old one still loads,
/// or never arrives. The new one shows, and never the old one.
#[gpui::test]
fn a_picture_changed_while_it_loads_shows_the_new_one(cx: &mut TestAppContext) {
    let (_, mut vcx, models, pics, _) = with_pictures(cx, "look", &[], 1);
    let old = Some("/api/v1/files/old");
    apply(&models, &mut vcx, 90, member(2, "fox", old));
    settle(&mut vcx);
    assert!(vcx.debug_bounds("avatar-member-2").is_none(), "a letter");
    pics.fail_from.store(0, std::sync::atomic::Ordering::SeqCst);
    let new = Some("/api/v1/files/new");
    apply(&models, &mut vcx, 91, member(2, "fox", new));
    assert!(drawn_soon(&mut vcx, "avatar-member-2"));
    let last = asked(&pics).pop().unwrap();
    assert!(last.starts_with("/api/v1/files/new/thumb"), "{last}");
}
