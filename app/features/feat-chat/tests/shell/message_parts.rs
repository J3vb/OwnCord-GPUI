//! The parts of a message with the keyboard: Tab goes through those of the
//! picked message.

use owncord_client::types::{ActionOutcome, DeltaKind, MessageKey, PollAction, UserId};

use super::polls::{poll, show, vote};
use super::row_keys::press;
use super::*;

fn picked(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<i64> {
    match vcx.read_entity(shell, |s, _| s.picked_message())? {
        MessageKey::Server(id) => Some(id.get()),
        MessageKey::Local(_) => None,
    }
}

fn in_composer(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> bool {
    vcx.update(|w, cx| shell.read(cx).composer().is_focused(w, cx))
}

/// Tab goes from the message to its choices, its links and its button, which
/// Enter presses. The message has the keyboard once the button is gone, and
/// after the last part comes the message box.
#[gpui::test]
fn a_poll_is_voted_on_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[], false, false));
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    press(&mut vcx, "shift-tab tab tab enter tab tab tab enter");
    assert_eq!(*sent.polls.borrow(), [vote(&[2])]);
    show(&models, &mut vcx, 11, poll([1, 1, 0], &[2], false, false));
    assert_eq!(
        picked(&shell, &mut vcx),
        Some(12),
        "the message stays picked"
    );
    press(&mut vcx, "tab enter");
    let polls = sent.polls.borrow().clone();
    assert!(matches!(&polls[1..], [PollAction::Vote { answers, .. }] if answers.is_empty()));

    press(&mut vcx, "tab escape");
    assert_eq!(
        picked(&shell, &mut vcx),
        Some(12),
        "from a part to its message"
    );
    press(&mut vcx, "escape");
    assert!(in_composer(&shell, &mut vcx));

    press(&mut vcx, "shift-tab");
    let tabs = (1..10).find(|_| {
        press(&mut vcx, "tab");
        in_composer(&shell, &mut vcx)
    });
    assert!(tabs.is_some_and(|n| n > 1), "{tabs:?}");
    assert_eq!(picked(&shell, &mut vcx), None);
}

/// The parts of a message that is not picked are no stops, and the arrows
/// leave a part for another message.
#[gpui::test]
fn tab_stops_only_in_the_picked_message(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[], false, false));
    press(&mut vcx, "shift-tab tab up");
    assert_eq!(picked(&shell, &mut vcx), Some(11));
    press(&mut vcx, "tab");
    assert!(in_composer(&shell, &mut vcx));
    press(&mut vcx, "enter");
    assert!(sent.polls.borrow().is_empty());
}

/// Messages of a blocked person that are folded away are skipped; their line
/// is picked, Enter shows them and the button on the line hides them again.
#[gpui::test]
fn the_line_of_blocked_messages_is_picked_for_them(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let users = [UserId::new(5).unwrap()].into();
    apply(&models, &mut vcx, 2, DeltaKind::BlocksChanged { users });
    press(&mut vcx, "shift-tab up up");
    assert_eq!(picked(&shell, &mut vcx), Some(9), "the line of 9 and 10");
    press(&mut vcx, "r");
    assert!(shell.read_with(&vcx, |s, cx| s.replying(cx)).is_none());
    assert_eq!(picked(&shell, &mut vcx), Some(9));
    press(&mut vcx, "up down down");
    assert_eq!(picked(&shell, &mut vcx), Some(11));

    press(&mut vcx, "up enter");
    bounds(&mut vcx, "message-row-8");
    press(&mut vcx, "down");
    assert_eq!(picked(&shell, &mut vcx), Some(10));
    press(&mut vcx, "up shift-tab enter");
    assert!(vcx.debug_bounds("message-row-8").is_none());
    assert_eq!(picked(&shell, &mut vcx), Some(9));
}

/// The author of the picked message is blocked: the line that takes its
/// place is picked.
#[gpui::test]
fn a_picked_message_that_folds_leaves_the_pick_to_its_line(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    press(&mut vcx, "shift-tab up up");
    assert_eq!(picked(&shell, &mut vcx), Some(10));
    let users = [UserId::new(5).unwrap()].into();
    apply(&models, &mut vcx, 2, DeltaKind::BlocksChanged { users });
    assert_eq!(picked(&shell, &mut vcx), Some(9));
    press(&mut vcx, "enter");
    bounds(&mut vcx, "message-row-9");
}

/// Retry and Delete under a message that was not sent.
#[gpui::test]
fn a_message_that_was_not_sent_is_sent_again_with_the_keyboard(cx: &mut TestAppContext) {
    use owncord_client::types::{FailReason, RowState};
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let id = ClientMessageId::new(1_800_000_000_000, [1; 16]).unwrap();
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[3]).clone();
    row.key = MessageKey::Local(id);
    row.client_message_id = Some(id);
    row.state = RowState::Failed(FailReason::Timeout);
    append(&models, &mut vcx, 2, Arc::new(row));
    press(&mut vcx, "shift-tab tab enter tab enter");
    let presses = sent.failed_presses.borrow().clone();
    assert_eq!(presses, [("retry", id), ("delete", id)]);
}

/// The words of a message that can be clicked are parts too: a spoiler opens,
/// and what it hid takes the next press.
#[gpui::test]
fn a_spoiler_and_its_link_open_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    vcx.update(|_, cx| owncord_services::init_trusted_sites(Arc::default(), cx));
    let said = &fixtures::messages_with(fixtures::GENERAL, &["see ||https://example.org/end||"])[0];
    let mut row = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    row.content = Arc::clone(&said.content);
    row.rich = Arc::clone(&said.rich);
    show(&models, &mut vcx, 10, Arc::new(row));
    press(&mut vcx, "shift-tab tab enter");
    assert_eq!(vcx.opened_url(), None, "the first press uncovers it");
    press(&mut vcx, "enter");
    let opened = vcx.opened_url();
    assert_eq!(opened.as_deref(), Some("https://example.org/end"));
    assert_eq!(picked(&shell, &mut vcx), Some(12));
    press(&mut vcx, "tab");
    assert!(in_composer(&shell, &mut vcx), "one stop, not one per span");
}
