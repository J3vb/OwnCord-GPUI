//! The poll card (UI-99) and "Create a poll" (UI-100).

use std::sync::Arc;

use super::*;
use owncord_client::types::{
    ActionOutcome, DeltaKind, MessagePoll, MessageRow, PollAction, PollAnswer, PollCount,
    PollDraft, PollResults, PollRow, Timestamp, WindowKey, WsErrorCode,
};

/// The poll drawn in row 11, the last: `votes` per answer, `mine` picked.
pub(super) fn poll(votes: [u64; 3], mine: &[i64], multi: bool, ended: bool) -> Arc<MessageRow> {
    let answer = |(answer_id, text): (i64, &str)| PollAnswer {
        answer_id,
        text: text.into(),
        emoji: (answer_id == 1).then(|| "🍕".into()),
    };
    let counts = (1..).zip(votes);
    let wire = MessagePoll {
        question: "What do we eat?".into(),
        answers: (1..).zip(["Pizza", "Sushi", "Tacos"]).map(answer).collect(),
        allow_multiselect: multi,
        expires_at: Timestamp("2099-01-01T00:00:00Z".into()),
        ended,
        results: PollResults {
            version: 1,
            total_voters: votes.iter().sum(),
            counts: counts
                .map(|(answer_id, count)| PollCount { answer_id, count })
                .collect(),
            me: mine.to_vec(),
        },
    };
    let mut r = (*fixtures::messages(fixtures::GENERAL, 12)[11]).clone();
    r.poll = Some(Arc::new(PollRow::from_wire(&wire)));
    Arc::new(r)
}

pub(super) fn show(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    row: Arc<MessageRow>,
) {
    let window = WindowKey(ch(fixtures::GENERAL));
    apply(models, vcx, rev, DeltaKind::MessageReplaced { window, row });
}

pub(super) fn vote(answers: &[i64]) -> PollAction {
    PollAction::Vote {
        message: row_id(11),
        answers: answers.to_vec(),
    }
}

/// How a poll ask of a test ends, when `poll_wait` is over.
pub(super) fn answer(sent: &Sent, cx: &App) -> gpui::Task<Option<ActionOutcome>> {
    let outcome = sent.poll_outcome.get();
    let timer = cx.background_executor().timer(sent.poll_wait.get());
    cx.background_executor().spawn(async move {
        timer.await;
        outcome
    })
}

/// Pick, Vote, then the results; Remove vote takes it back.
#[gpui::test]
fn a_poll_is_voted_on_and_shows_its_results(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[], false, false));
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    assert!(vcx.debug_bounds("poll-result-11-1").is_none());
    click(&mut vcx, "poll-vote-11");
    assert!(sent.polls.borrow().is_empty(), "nothing is picked yet");
    click(&mut vcx, "poll-choice-11-1");
    click(&mut vcx, "poll-choice-11-2");
    click(&mut vcx, "poll-vote-11");
    assert_eq!(*sent.polls.borrow(), [vote(&[2])], "one answer only");
    // Nothing moves before the server says so.
    assert!(vcx.debug_bounds("poll-result-11-2").is_none());
    show(&models, &mut vcx, 11, poll([1, 1, 0], &[2], false, false));
    assert!(vcx.debug_bounds("poll-mine-11-2").is_some());
    assert!(vcx.debug_bounds("poll-mine-11-1").is_none());
    assert!(vcx.debug_bounds("poll-vote-11").is_none());
    let bar = bounds(&mut vcx, "poll-bar-11-2").size.width;
    assert_eq!(bounds(&mut vcx, "poll-bar-11-1").size.width, bar, "a half");
    click(&mut vcx, "poll-remove-11");
    assert_eq!(sent.polls.borrow()[1..], [vote(&[])]);

    // Several answers, sent in order; the results can be seen before.
    show(&models, &mut vcx, 12, poll([1, 0, 0], &[], true, false));
    click(&mut vcx, "poll-show-11");
    assert!(vcx.debug_bounds("poll-result-11-3").is_some());
    click(&mut vcx, "poll-back-11");
    for name in ["poll-choice-11-3", "poll-choice-11-2", "poll-choice-11-1"] {
        click(&mut vcx, name);
    }
    click(&mut vcx, "poll-choice-11-2");
    click(&mut vcx, "poll-vote-11");
    assert_eq!(sent.polls.borrow()[2..], [vote(&[1, 3])]);
}

/// A vote the server refuses says why and keeps what was picked; a poll that
/// ended takes no more.
#[gpui::test]
fn a_refused_vote_keeps_the_pick_and_an_ended_poll_takes_none(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[], false, false));
    let limited = ActionOutcome::Refused(Some(WsErrorCode::RateLimited));
    sent.poll_outcome.set(Some(limited));
    click(&mut vcx, "poll-choice-11-3");
    click(&mut vcx, "poll-vote-11");
    assert!(vcx.debug_bounds("poll-error-11").is_some());
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    click(&mut vcx, "poll-vote-11");
    assert!(vcx.debug_bounds("poll-error-11").is_none());
    assert_eq!(*sent.polls.borrow(), [vote(&[3]), vote(&[3])]);

    show(&models, &mut vcx, 11, poll([1, 0, 0], &[], false, true));
    assert!(vcx.debug_bounds("poll-result-11-1").is_some());
    for gone in ["poll-vote-11", "poll-end-11", "poll-show-11"] {
        assert!(vcx.debug_bounds(gone).is_none(), "{gone}");
    }
}

/// Ending asks first.
#[gpui::test]
fn ending_a_poll_asks_first(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[1], false, false));
    click(&mut vcx, "poll-end-11");
    click(&mut vcx, "end-poll-cancel");
    assert!(sent.polls.borrow().is_empty());
    click(&mut vcx, "poll-end-11");
    click(&mut vcx, "end-poll-confirm");
    let end = PollAction::End {
        message: row_id(11),
    };
    assert_eq!(*sent.polls.borrow(), [end]);
    assert!(vcx.debug_bounds("poll-end-11").is_none(), "once");
}

/// Opens "Create a poll" from the message box's "+", its first row here:
/// these tests have no uploads.
fn create(vcx: &mut VisualTestContext) {
    click(vcx, "plus");
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("create-poll").is_some());
}

/// Edge case (b): a post that was not confirmed is sent again under the same
/// id, and another poll gets another one.
#[gpui::test]
fn posting_again_keeps_the_id_until_the_poll_changes(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx) = open(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    create(&mut vcx);
    vcx.simulate_input("Lunch?");
    click(&mut vcx, "create-poll-confirm");
    assert!(sent.polls.borrow().is_empty(), "no answers yet");
    vcx.simulate_keystrokes("enter");
    vcx.simulate_input("Pizza");
    vcx.simulate_keystrokes("enter");
    vcx.simulate_input("Sushi");
    // Enter in the last answer adds one, which stays blank.
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("poll-answer-2").is_some());
    click(&mut vcx, "poll-multi");

    sent.poll_outcome.set(Some(ActionOutcome::Unconfirmed));
    click(&mut vcx, "create-poll-confirm");
    assert!(vcx.debug_bounds("create-poll-error").is_some());
    click(&mut vcx, "create-poll-confirm");
    vcx.simulate_input("Soup");
    vcx.run_until_parked();
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    click(&mut vcx, "create-poll-confirm");
    assert!(vcx.debug_bounds("create-poll").is_none(), "posted");

    let polls = sent.polls.borrow();
    let sent: Vec<_> = polls
        .iter()
        .map(|p| match p {
            PollAction::Create { channel, id, draft } => {
                assert_eq!(*channel, ch(fixtures::GENERAL));
                assert_eq!((draft.question.as_str(), draft.multi), ("Lunch?", true));
                let texts = draft.answers.iter().map(|(t, _)| t.as_str());
                (*id, texts.collect::<Vec<_>>())
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sent[0], sent[1], "the same poll, the same id");
    assert_eq!(sent[0].1, ["Pizza", "Sushi", ""]);
    assert_ne!(sent[2].0, sent[0].0);
    assert_eq!(sent[2].1, ["Pizza", "Sushi", "Soup"]);
}

/// An answer takes an emoji from the picker, which closes before the dialog
/// does; an answer can go while two are left.
#[gpui::test]
fn an_answer_takes_an_emoji_and_can_be_removed(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    create(&mut vcx);
    vcx.simulate_input("Lunch?");
    click(&mut vcx, "poll-emoji-1");
    let open =
        |vcx: &mut VisualTestContext| shell.read_with(vcx, |s, _| s.reaction_picker().is_some());
    assert!(open(&mut vcx));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!open(&mut vcx));
    assert!(vcx.debug_bounds("create-poll").is_some(), "one at a time");
    click(&mut vcx, "poll-emoji-1");
    vcx.simulate_input("pizza");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(!open(&mut vcx));

    click(&mut vcx, "poll-answer-0");
    vcx.simulate_input("a");
    click(&mut vcx, "poll-answer-1");
    vcx.simulate_input("b");
    click(&mut vcx, "poll-add");
    vcx.simulate_input("c");
    click(&mut vcx, "poll-remove-0");
    click(&mut vcx, "poll-remove-0");
    click(&mut vcx, "create-poll-confirm");
    let polls = sent.polls.borrow();
    let [PollAction::Create { draft, .. }] = polls.as_slice() else {
        panic!("{polls:?}");
    };
    let want = [("b", "🍕"), ("c", "")];
    assert_eq!(
        draft.answers,
        want.map(|(t, e)| (t.to_owned(), e.to_owned()))
    );
}

/// More answers than there is room for: the one that gets the keyboard
/// scrolls into view, a new one and one that Tab goes back to.
#[gpui::test]
fn the_answer_with_the_keyboard_is_in_view(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(900.)));
    // The keyboard comes and goes only in a window that has it.
    vcx.update(|w, _| w.activate_window());
    vcx.run_until_parked();
    create(&mut vcx);
    for _ in 0..7 {
        click(&mut vcx, "poll-add");
    }
    vcx.run_until_parked();
    let last = bounds(&mut vcx, "poll-answer-8");
    assert!(last.bottom() <= bounds(&mut vcx, "poll-add").top());
    let question = bounds(&mut vcx, "poll-question").bottom();
    assert!(bounds(&mut vcx, "poll-answer-0").top() < question);
    // Its emoji, and then the cross and the field of each one before it.
    for _ in 0..24 {
        vcx.simulate_keystrokes("shift-tab");
        vcx.run_until_parked();
    }
    assert!(bounds(&mut vcx, "poll-answer-0").top() > question);
}

/// An answer's emoji can be picked with the keyboard, at its button and not
/// where the pointer is.
#[gpui::test]
fn a_key_opens_the_emoji_of_an_answer(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    create(&mut vcx);
    vcx.simulate_mouse_move(
        gpui::point(px(1270.), px(10.)),
        None,
        gpui::Modifiers::none(),
    );
    super::row_keys::press(&mut vcx, "tab enter");
    let (button, there) = (
        bounds(&mut vcx, "poll-emoji-0"),
        bounds(&mut vcx, "emoji-picker"),
    );
    assert_eq!(there.left(), button.left());
}

/// A click beside the window closes it only while nothing was typed; Escape
/// closes it always.
#[gpui::test]
fn a_click_beside_a_started_poll_keeps_it(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    let beside = |vcx: &mut VisualTestContext| {
        vcx.simulate_click(gpui::point(px(5.), px(450.)), gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.debug_bounds("create-poll").is_some()
    };
    create(&mut vcx);
    assert!(!beside(&mut vcx));
    create(&mut vcx);
    vcx.simulate_input("Lunch?");
    assert!(beside(&mut vcx));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("create-poll").is_none());
}

/// The settings can take the row out of the "+".
#[gpui::test]
fn the_poll_row_can_be_hidden(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx) = open(cx, size(px(1280.), px(900.)));
    let bar = feat_chat::ChatBar {
        stickers: false,
        polls: false,
        ..feat_chat::ChatBar::default()
    };
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("plus").is_some());
    vcx.update(|_, cx| bar.set(cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("plus").is_none(), "nothing left in it");
}

/// Close to tray drops the window: an answer that was picked there is there
/// in the next one, and what the server says in between counts.
#[gpui::test]
fn a_picked_answer_outlives_a_closed_window(cx: &mut TestAppContext) {
    let size = size(px(1280.), px(900.));
    let (shell, sent, mut vcx, models) = open_with_models(cx, size);
    show(&models, &mut vcx, 10, poll([1, 0, 0], &[], false, false));
    click(&mut vcx, "poll-choice-11-2");
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let wait = Duration::from_secs(5);
    sent.poll_wait.set(wait);
    let limited = ActionOutcome::Refused(Some(WsErrorCode::RateLimited));
    sent.poll_outcome.set(Some(limited));
    let (shell, mut vcx) = reopen::reopen_with(cx, &models, size, &sent);
    click(&mut vcx, "poll-vote-11");
    assert_eq!(*sent.polls.borrow(), [vote(&[2])]);
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let (_shell, mut vcx) = reopen::reopen_with(cx, &models, size, &sent);
    assert!(vcx.debug_bounds("poll-error-11").is_none());
    vcx.executor().advance_clock(wait);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("poll-error-11").is_some());
    click(&mut vcx, "poll-vote-11");
    assert_eq!(*sent.polls.borrow(), [vote(&[2]), vote(&[2])]);
}

/// A box that takes no messages offers no poll either.
#[gpui::test]
fn a_locked_box_offers_no_poll(cx: &mut TestAppContext) {
    let (_shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    bounds(&mut vcx, "plus");
    posting(&models, &mut vcx, 2, (false, true), None);
    assert!(vcx.debug_bounds("plus").is_none(), "nothing left in it");
}

/// The texts of the poll sent last, and its id.
fn last_poll(sent: &Sent) -> (owncord_client::types::ClientMessageId, PollDraft) {
    match sent.polls.borrow().last() {
        Some(PollAction::Create { id, draft, .. }) => (*id, draft.clone()),
        other => panic!("{other:?}"),
    }
}

/// The window goes to the tray while a poll is written: "Create a poll" has
/// it again, under the id it was sent with. Cancel drops it.
#[gpui::test]
fn the_tray_keeps_a_poll_that_is_written(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    create(&mut vcx);
    for text in ["Lunch?", "Pizza", "Sushi", "Soup"] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
    }
    click(&mut vcx, "poll-multi");
    sent.poll_outcome.set(Some(ActionOutcome::Unconfirmed));
    click(&mut vcx, "create-poll-confirm");
    let first = last_poll(&sent);

    let (shell, mut vcx) = to_the_tray_and_back(shell, vcx, &models, &sent);
    assert!(vcx.debug_bounds("create-poll").is_none());
    create(&mut vcx);
    click(&mut vcx, "create-poll-confirm");
    assert_eq!(sent.polls.borrow().len(), 2);
    assert_eq!(last_poll(&sent), first);
    assert_eq!(first.1.answers[2].0, "Soup");
    assert!(first.1.multi);

    click(&mut vcx, "create-poll-cancel");
    create(&mut vcx);
    let asked = sent.polls.borrow().len();
    click(&mut vcx, "create-poll-confirm");
    assert_eq!(sent.polls.borrow().len(), asked, "it is empty");
    drop(shell);
}

/// Edge case: the poll is on its way when the window goes, and is posted
/// while there is none.
#[gpui::test]
fn a_poll_posted_in_the_tray_is_not_there_again(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    vcx.run_until_parked();
    create(&mut vcx);
    for text in ["Lunch?", "Pizza", "Sushi"] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
    }
    sent.poll_outcome.set(Some(ActionOutcome::Done));
    sent.poll_wait.set(std::time::Duration::from_secs(5));
    click(&mut vcx, "create-poll-confirm");
    assert_eq!(sent.polls.borrow().len(), 1);
    let (shell, mut vcx) = to_the_tray_and_back(shell, vcx, &models, &sent);
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(6));
    vcx.run_until_parked();
    create(&mut vcx);
    click(&mut vcx, "create-poll-confirm");
    assert_eq!(sent.polls.borrow().len(), 1, "it is empty");

    // The dialog has it back before the answer comes: the answer closes it.
    for text in ["Dinner?", "Pizza", "Sushi"] {
        vcx.simulate_input(text);
        vcx.simulate_keystrokes("enter");
    }
    click(&mut vcx, "create-poll-confirm");
    assert_eq!(sent.polls.borrow().len(), 2);
    let (_shell, mut vcx) = to_the_tray_and_back(shell, vcx, &models, &sent);
    create(&mut vcx);
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(6));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("create-poll").is_none());
}
