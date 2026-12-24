//! "Forward message" and the forwarded message (UI-101).

use std::sync::Arc;

use super::*;
use owncord_client::types::{
    ActionOutcome, DeltaKind, ForwardAction, MessageForward, Timestamp, WindowKey, WsErrorCode,
};

/// The shell with one DM, and "Forward message" open for row 3.
fn start(cx: &mut TestAppContext) -> (Rc<Sent>, VisualTestContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    vcx.update(|_, cx| {
        let dm = fixtures::dm(40, "heron", 5, "hi");
        fixtures::set_dms(&models, session(), vec![dm], cx);
    });
    let menu = message_menu(&shell, &mut vcx, 3);
    pick(&mut vcx, &menu, "Forward");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("forward").is_some());
    (sent, vcx)
}

fn to(action: &ForwardAction) -> (i64, Option<&str>) {
    match action {
        ForwardAction::Copy { to, .. } => (to.get(), None),
        ForwardAction::Note { to, text, .. } => (to.get(), Some(text)),
    }
}

fn id(action: &ForwardAction) -> owncord_client::types::ClientMessageId {
    match action {
        ForwardAction::Copy { id, .. } | ForwardAction::Note { id, .. } => *id,
    }
}

/// Picked with the keys and with the mouse, a channel and a DM get the
/// message and then the text.
#[gpui::test]
fn a_message_goes_to_a_channel_and_a_dm_with_a_text(cx: &mut TestAppContext) {
    let (sent, mut vcx) = start(cx);
    click(&mut vcx, "forward-confirm");
    assert!(sent.forwards.borrow().is_empty(), "nothing is picked");
    vcx.simulate_input("gam");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("forward-picked-2").is_some());
    vcx.simulate_keystrokes("ctrl-a backspace");
    vcx.run_until_parked();
    click(&mut vcx, "forward-target-1");
    click(&mut vcx, "forward-target-1");
    click(&mut vcx, "forward-target-40");
    click(&mut vcx, "forward-note");
    vcx.simulate_input("look");
    click(&mut vcx, "forward-confirm");
    let all = sent.forwards.borrow();
    let targets: Vec<_> = all.iter().map(to).collect();
    let note = Some("look");
    assert_eq!(targets, [(2, None), (2, note), (40, None), (40, note)]);
    assert!(vcx.debug_bounds("forward").is_none(), "closed");
}

/// A click beside the window closes it, but not once a text was typed.
#[gpui::test]
fn a_click_beside_keeps_a_typed_text(cx: &mut TestAppContext) {
    let (_, mut vcx) = start(cx);
    click(&mut vcx, "forward-note");
    vcx.simulate_input("look");
    vcx.simulate_click(gpui::point(px(5.), px(450.)), gpui::Modifiers::none());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("forward").is_some());
}

/// Edge case (b): one target fails; the window says so, and Retry sends
/// that one again under the same id.
#[gpui::test]
fn only_the_failed_target_is_sent_again_under_its_id(cx: &mut TestAppContext) {
    let (sent, mut vcx) = start(cx);
    click(&mut vcx, "forward-target-1");
    click(&mut vcx, "forward-target-40");
    let refused = ActionOutcome::Refused(Some(WsErrorCode::RateLimited));
    let answers = [Some(refused), Some(ActionOutcome::Done)];
    sent.forward_outcomes.borrow_mut().extend(answers);
    click(&mut vcx, "forward-confirm");
    assert!(vcx.debug_bounds("forward-result-1").is_some());
    assert!(vcx.debug_bounds("forward-result-40").is_some());
    click(&mut vcx, "forward-confirm");
    let all = sent.forwards.borrow();
    assert_eq!(all.iter().map(|a| to(a).0).collect::<Vec<_>>(), [1, 40, 1]);
    assert_eq!(id(&all[0]), id(&all[2]));
    assert_ne!(id(&all[0]), id(&all[1]));
    assert!(vcx.debug_bounds("forward").is_none());
}

/// A forwarded message says where it comes from; Jump is there while the
/// original is.
#[gpui::test]
fn a_forwarded_message_names_its_place_and_jumps(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    let show = |vcx: &mut VisualTestContext, rev, channel, message| {
        let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
        row.forward = Some(Arc::new(MessageForward {
            source_channel_id: ch(channel),
            source_message_id: message,
            source_timestamp: Timestamp("2026-03-14T10:30:00Z".into()),
        }));
        let window = WindowKey(ch(fixtures::GENERAL));
        let row = Arc::new(row);
        apply(
            &models,
            vcx,
            rev,
            DeltaKind::MessageReplaced { window, row },
        );
    };
    show(&mut vcx, 10, 2, Some(row_id(3)));
    assert!(vcx.debug_bounds("forward-11").is_some());
    show(&mut vcx, 11, 2, None);
    assert!(vcx.debug_bounds("forward-jump-11").is_none(), "deleted");
    show(&mut vcx, 12, 999, Some(row_id(3)));
    assert!(vcx.debug_bounds("forward-jump-11").is_none(), "not visible");
    show(&mut vcx, 13, 2, Some(row_id(3)));
    click(&mut vcx, "forward-jump-11");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(2)));
}
