//! Messages of blocked people in the chat (UI-85).

use owncord_client::types::{DeltaGroup, DeltaKind, JumpLanding, Rev, UserId};

use super::*;

fn apply(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, kind: DeltaKind) {
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(session(), Rev(2), vec![kind]), cx);
        });
    });
    vcx.run_until_parked();
}

fn block(users: &[i64]) -> DeltaKind {
    DeltaKind::BlocksChanged {
        users: users.iter().map(|u| UserId::new(*u).unwrap()).collect(),
    }
}

/// The sample's rows 8 and 9 are user 5's.
const THEM: i64 = 5;

#[gpui::test]
fn blocked_messages_fold_and_show_again(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("message-row-8").is_some());
    apply(&models, &mut vcx, block(&[THEM]));
    let line = bounds(&mut vcx, "blocked-run-8");
    assert!(vcx.debug_bounds("message-row-8").is_none());
    assert!(vcx.debug_bounds("message-row-9").is_none());
    let after = bounds(&mut vcx, "message-row-10");
    assert_eq!(after.origin.y, line.bottom(), "no gap and no overlap");

    click(&mut vcx, "blocked-toggle-8");
    let (line, first) = (
        bounds(&mut vcx, "blocked-run-8"),
        bounds(&mut vcx, "message-row-8"),
    );
    assert!(line.bottom() <= first.origin.y, "the line stays above");
    assert!(vcx.debug_bounds("message-row-9").is_some());

    click(&mut vcx, "blocked-toggle-8");
    assert!(vcx.debug_bounds("message-row-9").is_none());

    apply(&models, &mut vcx, block(&[]));
    assert!(vcx.debug_bounds("blocked-run-8").is_none());
    assert!(vcx.debug_bounds("message-row-9").is_some());
}

/// A jump into a folded run opens it, so the message it is about is seen.
#[gpui::test]
fn a_jump_to_a_blocked_message_shows_it(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    apply(&models, &mut vcx, block(&[THEM]));
    let jump = DeltaKind::JumpTarget {
        window: WindowKey(ch(fixtures::GENERAL)),
        message: row_id(9),
        landing: JumpLanding::Found,
    };
    apply(&models, &mut vcx, jump);
    assert!(vcx.debug_bounds("message-row-9").is_some());
    assert!(vcx.debug_bounds("jump-flash").is_some());
}

fn seen(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// Pins of blocked people are left out and counted, in the pop-out and over a
/// thread. Show brings them back until the list closes (UI-190).
#[gpui::test]
fn pins_of_blocked_people_are_left_out(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (them, other) = (pinned(8), pinned(3));
    assert_eq!(them.author.get(), THEM);
    let both = [other.author.get(), THEM];
    *sent.pins.borrow_mut() = vec![Arc::clone(&them), other, them];
    apply(&models, &mut vcx, block(&[THEM]));
    click(&mut vcx, "toggle-pins");
    let (card, line) = (bounds(&mut vcx, "pin-card-0"), bounds(&mut vcx, "left-out"));
    assert!(!seen(&mut vcx, "pin-card-1"));
    assert!(line.top() >= card.bottom(), "under the list");

    // Nothing but blocked people: the line, and no word of an empty list.
    apply(&models, &mut vcx, block(&both));
    assert!(!seen(&mut vcx, "pin-card-0") && !seen(&mut vcx, "pins-empty"));
    // From the keyboard: Close, then Show.
    row_keys::press(&mut vcx, "tab tab enter");
    assert!(seen(&mut vcx, "pin-card-2") && !seen(&mut vcx, "left-out"));

    // An unblock and a new block count at once, after Show too.
    apply(&models, &mut vcx, block(&[THEM]));
    assert!(seen(&mut vcx, "pin-card-2"));
    apply(&models, &mut vcx, block(&both));
    assert!(seen(&mut vcx, "pin-card-1") && !seen(&mut vcx, "pin-card-2"));
    click(&mut vcx, "left-out-show");
    assert!(seen(&mut vcx, "pin-card-2"));
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(!seen(&mut vcx, "pins-panel"), "the keys go on working");

    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    vcx.update(|_, cx| {
        navigator.update(cx, |n, cx| {
            n.open_channel(session(), ch(2));
            cx.notify();
        });
    });
    vcx.run_until_parked();
    click(&mut vcx, "toggle-pins");
    assert!(seen(&mut vcx, "left-out") && !seen(&mut vcx, "pin-card-0"));
}

#[gpui::test]
fn a_threads_pins_leave_out_blocked_people(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = vec![pinned(8)];
    apply(&models, &mut vcx, block(&[THEM]));
    thread_delta(&models, &mut vcx, 3, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-pins-button");
    assert!(seen(&mut vcx, "left-out") && !seen(&mut vcx, "pin-card-0"));
    click(&mut vcx, "left-out-show");
    assert!(seen(&mut vcx, "pin-card-0") && !seen(&mut vcx, "left-out"));
    click(&mut vcx, "thread-pins-button");
    click(&mut vcx, "thread-pins-button");
    assert!(seen(&mut vcx, "left-out"));
}

/// The message a thread hangs on folds over the replies as it does in the
/// chat, and folds again when the thread is opened again.
#[gpui::test]
fn the_start_of_a_thread_by_somebody_blocked_folds(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let starter = fixtures::messages(fixtures::GENERAL, 12)[3].author.get();
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    assert!(seen(&mut vcx, "thread-starter"));
    assert!(!seen(&mut vcx, "blocked-run-starter"));

    apply(&models, &mut vcx, block(&[starter]));
    assert!(!seen(&mut vcx, "thread-starter") && seen(&mut vcx, "thread-count"));
    click(&mut vcx, "blocked-toggle-starter");
    let (line, message) = (
        bounds(&mut vcx, "blocked-run-starter"),
        bounds(&mut vcx, "thread-starter"),
    );
    assert!(line.bottom() <= message.top(), "the line stays above");
    click(&mut vcx, "blocked-toggle-starter");
    assert!(!seen(&mut vcx, "thread-starter"));

    click(&mut vcx, "blocked-toggle-starter");
    let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
    let to = |vcx: &mut VisualTestContext, thread| {
        vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                n.close_thread();
                cx.notify();
            });
        });
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                n.open_thread(thread);
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    to(&mut vcx, ch(50));
    assert!(!seen(&mut vcx, "thread-starter"));
    apply(&models, &mut vcx, block(&[]));
    assert!(seen(&mut vcx, "thread-starter"));
    assert!(!seen(&mut vcx, "blocked-run-starter"));
}
