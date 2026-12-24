//! The viewer's own status card (UI-84): a status for a while, the custom
//! status line with its counter and emoji, and when it clears.

use owncord_client::types::{DeltaGroup, DeltaKind, PresenceChange, PresenceRow, Rev, UserId};

use super::*;

const HOUR: i64 = 3_600_000;

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let b = bounds(vcx, name);
    vcx.simulate_click(b.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

fn own_row(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, row: PresenceRow) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let user = UserId::new(1).unwrap();
            m.servers.update(cx, |s, _| s.set_user(session(), user));
            let presence = Arc::new(row);
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(rev),
                    vec![DeltaKind::PresenceChanged { user, presence }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
}

fn now() -> i64 {
    owncord_viewmodel::now_unix_ms()
}

/// Idle, Do Not Disturb and Invisible fold their times open; a time sends the
/// status with its end, and the card then says until when.
#[gpui::test]
fn a_status_can_be_picked_for_a_while(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    click(&mut vcx, "user-identity");
    assert!(vcx.debug_bounds("status-times-online").is_none());
    assert!(vcx.debug_bounds("status-for-1h").is_none());
    let gap = |vcx: &mut VisualTestContext| {
        bounds(vcx, "user-identity").top() - bounds(vcx, "status-menu").bottom()
    };
    let shut = gap(&mut vcx);
    assert!(shut >= px(0.) && shut < px(12.), "{shut:?}");
    click(&mut vcx, "status-times-dnd");
    assert_eq!(gap(&mut vcx), shut, "it grows upwards");
    assert!(sent.statuses.borrow().is_empty(), "folding picks nothing");
    let before = now();
    click(&mut vcx, "status-for-1h");
    assert!(vcx.debug_bounds("status-menu").is_none());
    let change = sent.statuses.borrow()[0].clone();
    assert_eq!(change.status, Some(UserStatus::Dnd));
    assert_eq!(change.custom_status, None);
    let until = change.until_ms.unwrap();
    assert!((before + HOUR..=now() + HOUR).contains(&until));

    let mut row = PresenceRow::new(UserStatus::Dnd);
    row.until_ms = Some(until);
    own_row(&models, &mut vcx, 2, row);
    click(&mut vcx, "user-identity");
    bounds(&mut vcx, "status-until");
    click(&mut vcx, "status-times-invisible");
    click(&mut vcx, "status-for-forever");
    let change = sent.statuses.borrow()[1].clone();
    assert_eq!(change.status, Some(UserStatus::Invisible));
    assert_eq!(change.until_ms, None);
}

/// A typed line goes along with a status and with a press outside; Escape
/// drops it. An untouched one is not sent again.
#[gpui::test]
fn a_typed_custom_status_is_sent_once_however_the_card_closes(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input("lunch");
    click(&mut vcx, "status-idle");
    assert_eq!(
        sent.statuses.borrow().as_slice(),
        &[PresenceChange {
            status: Some(UserStatus::Idle),
            custom_status: Some("lunch".to_owned()),
            ..PresenceChange::default()
        }]
    );

    let mut row = PresenceRow::new(UserStatus::Idle);
    row.custom_status = Some(Arc::from("lunch"));
    own_row(&models, &mut vcx, 2, row);
    let outside = point(px(700.), px(300.));
    click(&mut vcx, "user-identity");
    vcx.simulate_click(outside, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("status-menu").is_none());
    assert_eq!(sent.statuses.borrow().len(), 1, "nothing changed");

    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input(" break");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("status-menu").is_none());
    assert_eq!(sent.statuses.borrow().len(), 1, "Escape drops it");

    click(&mut vcx, "user-identity");
    click(&mut vcx, "status-clear-custom");
    let last = sent.statuses.borrow().last().cloned().unwrap();
    assert_eq!(last.custom_status.as_deref(), Some(""));
    bounds(&mut vcx, "status-menu");
    // A press on the user bar closes the card and does not open it again.
    click(&mut vcx, "user-identity");
    assert!(vcx.debug_bounds("status-menu").is_none());
}

/// Edge case: the sign-in ends under the open card and the app goes on with
/// another server. What was typed is not for that one.
#[gpui::test]
fn the_card_goes_with_its_server_and_sends_nothing(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    let other = SessionId::new(9).unwrap();
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let me = UserId::new(1).unwrap();
            m.servers.update(cx, |s, cx| {
                s.signed_in_behind("other.example", "Other", other, &[]);
                s.set_user(other, me);
                cx.notify();
            });
        });
    });
    vcx.run_until_parked();
    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input("lunch");
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let ended = vec![DeltaKind::SessionEnded];
            m.apply_group(DeltaGroup::new(session(), Rev(9), ended), cx);
        });
    });
    vcx.run_until_parked();
    let shown = vcx.update(|_, cx| models.read(cx).navigator.read(cx).session());
    assert_eq!(shown, Some(other));
    assert!(vcx.debug_bounds("status-menu").is_none());
    vcx.simulate_click(point(px(700.), px(300.)), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(sent.statuses.borrow().is_empty());
}

/// The line counts near its limit; past it Enter sends nothing and the card
/// stays, so the text can be shortened.
#[gpui::test]
fn a_custom_status_past_the_limit_is_not_sent(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, _) = open_with_models(cx, size(px(1280.), px(800.)));
    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status");
    vcx.simulate_input(&"a".repeat(99));
    assert!(vcx.debug_bounds("custom-status-count").is_none());
    vcx.simulate_input(&"b".repeat(30));
    bounds(&mut vcx, "custom-status-count");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    bounds(&mut vcx, "status-menu");
    assert!(sent.statuses.borrow().is_empty());
    vcx.simulate_keystrokes("backspace enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("status-menu").is_none());
    let text = sent.statuses.borrow()[0].custom_status.clone().unwrap();
    assert_eq!(text.chars().count(), 128);
}

/// The emoji picker opens over the card, which stays open; a pick lands in
/// the line.
#[gpui::test]
fn an_emoji_goes_into_the_custom_status(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, _) = open_with_models(cx, size(px(1280.), px(800.)));
    click(&mut vcx, "user-identity");
    click(&mut vcx, "custom-status-emoji");
    bounds(&mut vcx, "emoji-picker");
    click(&mut vcx, "emoji-0");
    assert!(vcx.debug_bounds("emoji-picker").is_none());
    bounds(&mut vcx, "status-menu");
    vcx.simulate_input(" hi");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    let text = sent.statuses.borrow()[0].custom_status.clone().unwrap();
    assert!(
        text.ends_with(" hi") && text.chars().count() > 3,
        "{text:?}"
    );
}

/// "Clear after" sends the line that is set again with its new end, and the
/// card says when the line goes.
#[gpui::test]
fn the_custom_status_clears_after_the_time_picked(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(800.)));
    let mut row = PresenceRow::new(UserStatus::Online);
    row.custom_status = Some(Arc::from("lunch"));
    own_row(&models, &mut vcx, 2, row.clone());
    click(&mut vcx, "user-identity");
    assert!(vcx.debug_bounds("status-clears").is_none());
    click(&mut vcx, "status-clear-after");
    // Today, 4 hours, 1 hour.
    let before = now();
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    let change = sent.statuses.borrow()[0].clone();
    assert_eq!(change.status, None, "the status stays as it is");
    assert_eq!(change.custom_status.as_deref(), Some("lunch"));
    let at = change.clear_at_ms.unwrap();
    assert!((before + HOUR..=now() + HOUR).contains(&at));
    bounds(&mut vcx, "status-menu");

    row.custom_until_ms = Some(at);
    own_row(&models, &mut vcx, 3, row);
    bounds(&mut vcx, "status-clears");
}
