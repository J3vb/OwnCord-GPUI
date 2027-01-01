//! The message a thread started from: above its replies, and its chip.

use super::*;
use owncord_client::types::{Byline, DeltaKind, MessageKey};

/// The starter of [`map_vote`] says `text`.
fn starter_says(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, text: &str) {
    let mut row = (*fixtures::messages_with(fixtures::GENERAL, &[text])[0]).clone();
    row.key = MessageKey::Server(row_id(3));
    row.thread = Some(ch(50));
    row.byline = Byline::Webhook { avatar_id: None };
    let window = WindowKey(ch(fixtures::GENERAL));
    let row = Arc::new(row);
    apply(models, vcx, rev, DeltaKind::MessageReplaced { window, row });
}

/// A long first message scrolls in its place and has its time; a short one
/// has nothing to scroll.
#[gpui::test]
fn a_long_starter_scrolls_above_the_replies(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    let wheel = |vcx: &mut VisualTestContext| {
        let at = bounds(vcx, "thread-starter-text").center();
        vcx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-60.))),
            ..Default::default()
        });
        vcx.run_until_parked();
        bounds(vcx, "thread-starter-words")
    };
    bounds(&mut vcx, "thread-starter-time");
    let before = bounds(&mut vcx, "thread-starter-words");
    assert_eq!(wheel(&mut vcx).top(), before.top(), "all of it shows");

    starter_says(&models, &mut vcx, 3, &"one more line\n".repeat(12));
    let before = bounds(&mut vcx, "thread-starter-words");
    let place = bounds(&mut vcx, "thread-starter-text");
    assert!(before.bottom() > place.bottom(), "longer than its place");
    assert!(wheel(&mut vcx).top() < before.top());
}

/// The chip marks an archived thread.
#[gpui::test]
fn the_chip_marks_an_archived_thread(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    bounds(&mut vcx, "thread-chip-3");
    assert!(vcx.debug_bounds("thread-chip-archived-3").is_none());
    let mut old = map_vote(true);
    old.archived = true;
    // The thread alone changes, not the message it started from.
    let threads = [Arc::new(old)].into();
    apply(&models, &mut vcx, 3, DeltaKind::ThreadsChanged { threads });
    bounds(&mut vcx, "thread-chip-archived-3");
}
