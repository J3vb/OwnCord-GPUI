//! What fingers do on a phone: swipes, drags, taps and holds.

use gpui::{
    BackGestureEvent, BackGesturePhase, InputEvent as _, Point, TouchEvent, TouchId, TouchPhase,
};

use super::*;
use owncord_client::types::DeltaKind;

/// As wide as an iPhone 16.
pub(super) const PHONE: Size<Pixels> = Size {
    width: px(393.),
    height: px(760.),
};

fn touch(vcx: &mut VisualTestContext, id: u64, phase: TouchPhase, position: Point<Pixels>) {
    let event = TouchEvent {
        id: TouchId(id),
        phase,
        position,
        predicted_position: None,
        force: None,
    };
    vcx.update(|w, cx| w.dispatch_event(event.to_platform_input(), cx));
    vcx.run_until_parked();
}

/// A finger goes down at `from` and moves by `by` in eight steps, a tenth of
/// a second apart.
fn drag(vcx: &mut VisualTestContext, from: Point<Pixels>, by: Point<Pixels>) -> Point<Pixels> {
    touch(vcx, 1, TouchPhase::Started, from);
    let mut at = from;
    for step in 1..=8_u8 {
        vcx.executor().advance_clock(Duration::from_millis(100));
        at = from + by * (f32::from(step) / 8.);
        touch(vcx, 1, TouchPhase::Moved, at);
    }
    vcx.executor().advance_clock(Duration::from_millis(100));
    at
}

pub(super) fn settle(vcx: &mut VisualTestContext) {
    vcx.executor().advance_clock(Duration::from_secs(3));
    vcx.run_until_parked();
    vcx.update(|w, _| w.refresh());
    vcx.run_until_parked();
}

pub(super) fn swipe(vcx: &mut VisualTestContext, from: Point<Pixels>, by: Point<Pixels>) {
    let at = drag(vcx, from, by);
    touch(vcx, 1, TouchPhase::Ended, at);
    settle(vcx);
}

fn back(vcx: &mut VisualTestContext, phases: &[(BackGesturePhase, f32)]) {
    for &(phase, progress) in phases {
        vcx.simulate_event(BackGestureEvent {
            phase,
            start_position: point(px(4.), px(300.)),
            progress,
        });
        vcx.run_until_parked();
    }
}

const COMMITTED: &[(BackGesturePhase, f32)] = &[
    (BackGesturePhase::Started, 0.),
    (BackGesturePhase::Progressed, 0.5),
    (BackGesturePhase::Committed, 1.),
];

pub(super) fn drawn(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

pub(super) fn right(by: f32) -> Point<Pixels> {
    point(px(by), px(0.))
}

/// The channel list follows the finger in from the left and stays, or goes
/// back when it was not far enough; a swipe back sends it away.
#[gpui::test]
fn a_swipe_brings_in_the_channels(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let from = bounds(&mut vcx, "message-row-9").center() - right(100.);
    swipe(&mut vcx, from, right(40.));
    assert!(!drawn(&mut vcx, "sidebar-overlay"), "too short");

    let at = drag(&mut vcx, from, right(120.));
    let list = bounds(&mut vcx, "sidebar-overlay");
    assert!(
        (list.right() - px(120.)).abs() <= px(2.),
        "under the finger: {list:?}"
    );
    touch(&mut vcx, 1, TouchPhase::Ended, at);
    settle(&mut vcx);
    let list = bounds(&mut vcx, "sidebar-overlay");
    assert_eq!(list.left(), px(6.));

    swipe(&mut vcx, list.center(), right(-150.));
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// The member list comes from the right. Straight up or down scrolls.
#[gpui::test]
fn a_swipe_brings_in_the_members(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let header = bounds(&mut vcx, "main-title").center();
    swipe(&mut vcx, header, right(-160.));
    let list = bounds(&mut vcx, "member-overlay");
    assert_eq!(list.right(), px(393. - 6.));
    swipe(&mut vcx, list.center(), right(-160.));
    assert!(drawn(&mut vcx, "member-overlay"), "it has no further to go");
    swipe(&mut vcx, list.center(), point(px(10.), px(-160.)));
    assert!(drawn(&mut vcx, "member-overlay"), "that was a scroll");
    swipe(&mut vcx, list.center(), right(120.));
    assert!(!drawn(&mut vcx, "member-overlay"));
}

/// Edge case: the system takes the finger away in the middle of a swipe.
#[gpui::test]
fn an_interrupted_swipe_opens_nothing(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let from = bounds(&mut vcx, "message-row-9").center() - right(100.);
    let at = drag(&mut vcx, from, right(200.));
    assert!(drawn(&mut vcx, "sidebar-overlay"));
    touch(&mut vcx, 1, TouchPhase::Cancelled, at);
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// Edge case: the phone turns to a wide window in the middle of a swipe.
#[gpui::test]
fn a_window_that_widens_drops_the_swipe(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let from = bounds(&mut vcx, "message-row-9").center() - right(100.);
    let at = drag(&mut vcx, from, right(200.));
    vcx.simulate_resize(size(px(900.), px(600.)));
    vcx.run_until_parked();
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
    touch(&mut vcx, 1, TouchPhase::Ended, at);
    settle(&mut vcx);
    vcx.simulate_resize(PHONE);
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// A message pulled left is replied to, once it shows that it will be.
#[gpui::test]
fn a_message_pulled_left_is_replied_to(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let from = bounds(&mut vcx, "message-row-9").center();
    swipe(&mut vcx, from, right(-40.));
    assert!(!drawn(&mut vcx, "reply-bar"), "too short");

    let body = bounds(&mut vcx, "message-body-9");
    let at = drag(&mut vcx, from, right(-120.));
    assert_eq!(
        bounds(&mut vcx, "message-body-9").left(),
        body.left() - px(64.)
    );
    assert!(drawn(&mut vcx, "swipe-reply"));
    assert!(!drawn(&mut vcx, "member-overlay"));
    touch(&mut vcx, 1, TouchPhase::Ended, at);
    settle(&mut vcx);
    assert!(drawn(&mut vcx, "reply-bar"));
    assert!(!drawn(&mut vcx, "swipe-reply"));
    assert_eq!(bounds(&mut vcx, "message-body-9").left(), body.left());
}

/// Code that is wider than the message scrolls sideways under the finger.
#[gpui::test]
fn wide_code_keeps_its_swipe(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, PHONE);
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    let code = format!("```\n{}\n```", "wide ".repeat(60));
    row.set_content(&code);
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    let kind = DeltaKind::MessageReplaced { window, row };
    apply(&models, &mut vcx, 2, kind);
    let from = bounds(&mut vcx, "message-body-11").center();
    swipe(&mut vcx, from, right(-120.));
    assert!(!drawn(&mut vcx, "reply-bar"));
    swipe(&mut vcx, from, right(200.));
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// The swipe from the edge of the screen closes what is on top, and brings
/// in the channel list where nothing is.
#[gpui::test]
fn the_swipe_back_closes_what_is_on_top(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    vcx.dispatch_action(feat_chat::actions::ToggleMembers);
    vcx.run_until_parked();
    assert!(drawn(&mut vcx, "member-overlay"));
    back(&mut vcx, COMMITTED);
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "member-overlay"));
    assert!(!drawn(&mut vcx, "sidebar-overlay"));

    let cancelled = [
        COMMITTED[0],
        COMMITTED[1],
        (BackGesturePhase::Cancelled, 0.),
    ];
    back(&mut vcx, &cancelled);
    settle(&mut vcx);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
    back(&mut vcx, COMMITTED);
    settle(&mut vcx);
    assert_eq!(bounds(&mut vcx, "sidebar-overlay").left(), px(6.));
}

/// A thread lies over the chat and closes too, also right after a key.
#[gpui::test]
fn the_swipe_back_closes_a_thread(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, PHONE);
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(drawn(&mut vcx, "thread-overlay"));
    vcx.simulate_keystrokes("a");
    back(&mut vcx, COMMITTED);
    settle(&mut vcx);
    assert_eq!(thread_shown(&shell, &mut vcx), None);
    assert!(!drawn(&mut vcx, "sidebar-overlay"));
}

/// A held message opens its menu, also where the finger is on its text.
#[gpui::test]
fn a_held_message_opens_its_menu(cx: &mut TestAppContext) {
    let (_, _, mut vcx) = open(cx, PHONE);
    let body = bounds(&mut vcx, "message-body-9");
    let at = body.origin + point(px(12.), body.size.height / 2.);
    touch(&mut vcx, 1, TouchPhase::Started, at);
    vcx.executor().advance_clock(Duration::from_millis(600));
    vcx.run_until_parked();
    assert!(drawn(&mut vcx, "menu-tiles"));
    touch(&mut vcx, 1, TouchPhase::Ended, at);
    settle(&mut vcx);
    assert!(
        drawn(&mut vcx, "menu-tiles"),
        "it stays when the finger lifts"
    );
}

/// The edge of the member list follows a finger as it does the mouse, and a
/// double tap gives the default back.
#[gpui::test]
fn a_finger_drags_an_edge(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let width = |vcx: &mut VisualTestContext| bounds(vcx, "member-list").size.width;
    let from = bounds(&mut vcx, "member-list-edge").center();
    swipe(&mut vcx, from, right(-60.));
    assert_eq!(width(&mut vcx), px(300.));
    let kept = vcx.update(|_, cx| models.read(cx).layout.read(cx).member_width());
    assert_eq!(kept, Some(300));

    let at = bounds(&mut vcx, "member-list-edge").center();
    for _ in 0..2 {
        touch(&mut vcx, 1, TouchPhase::Started, at);
        touch(&mut vcx, 1, TouchPhase::Ended, at);
    }
    settle(&mut vcx);
    assert_eq!(width(&mut vcx), px(240.));
}

/// Pictures: a swipe steps, two fingers zoom, one moves the larger picture,
/// and a swipe down closes the viewer.
#[gpui::test]
fn fingers_in_the_viewer(cx: &mut TestAppContext) {
    let (shell, mut vcx, _, _, _) = with_pictures(cx, "trip", &["p0", "p1", "p2"], 0);
    click(&mut vcx, "picture-12-1");
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));
    let middle = bounds(&mut vcx, "image-viewer").center();
    swipe(&mut vcx, middle, right(-120.));
    assert_eq!(viewer(&shell, &mut vcx), Some((2, 3)));
    swipe(&mut vcx, middle, right(120.));
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)));
    assert!(drawn_soon(&mut vcx, "image-viewer-picture"));

    let zoom = |vcx: &mut VisualTestContext| vcx.update(|_, cx| shell.read(cx).viewer_zoom(cx));
    touch(&mut vcx, 1, TouchPhase::Started, middle - right(50.));
    touch(&mut vcx, 2, TouchPhase::Started, middle + right(50.));
    touch(&mut vcx, 2, TouchPhase::Moved, middle + right(150.));
    touch(&mut vcx, 1, TouchPhase::Moved, middle - right(150.));
    touch(&mut vcx, 1, TouchPhase::Ended, middle - right(150.));
    touch(&mut vcx, 2, TouchPhase::Ended, middle + right(150.));
    settle(&mut vcx);
    let larger = zoom(&mut vcx).unwrap();
    assert!((280..=320).contains(&larger), "three times: {larger}");

    let place = bounds(&mut vcx, "image-viewer-picture").center();
    swipe(&mut vcx, middle, right(-40.));
    assert_eq!(viewer(&shell, &mut vcx), Some((1, 3)), "moved, not stepped");
    let moved = bounds(&mut vcx, "image-viewer-picture").center();
    assert!(moved.x < place.x, "{place:?} {moved:?}");

    click(&mut vcx, "image-viewer-fit");
    swipe(&mut vcx, middle, point(px(0.), px(200.)));
    assert_eq!(viewer(&shell, &mut vcx), None);
}

/// A finger that stays on somebody in a call opens their volume, also right
/// after the swipe that brought in the list. The volume follows a finger.
#[gpui::test]
fn a_held_person_in_a_call_has_their_volume(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, PHONE);
    swipe(&mut vcx, point(px(100.), px(300.)), right(160.));
    let row = bounds(&mut vcx, "participant-2").center();
    touch(&mut vcx, 1, TouchPhase::Started, row);
    vcx.executor().advance_clock(Duration::from_millis(600));
    vcx.run_until_parked();
    touch(&mut vcx, 1, TouchPhase::Ended, row);
    settle(&mut vcx);
    let slider = bounds(&mut vcx, "volume-slider");
    swipe(&mut vcx, slider.center(), right(slider.size.width / px(4.)));
    let sounds = sent.peer_sounds.borrow();
    let volume = sounds.values().next().expect("a volume").volume;
    assert!((140..=160).contains(&volume.percent()), "{volume:?}");
}
