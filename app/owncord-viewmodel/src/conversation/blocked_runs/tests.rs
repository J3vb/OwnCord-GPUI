//! Tests of `blocked_runs`.

use std::sync::Arc;

use jiff::tz::TimeZone;
use owncord_client::types::{
    Byline, ChannelId, ChatMessageKind, Delta, DeltaKind, JumpLanding, MessageKind, Rev, RowState,
    SessionId, WindowKey, rich_of,
};
use proptest::prelude::*;

use super::*;

const W: WindowKey = WindowKey(match ChannelId::new(1) {
    Some(c) => c,
    None => panic!(),
});
const SPAM: i64 = 9;

fn key(id: i64) -> MessageKey {
    MessageKey::Server(MessageId::new(id).unwrap())
}

fn msg(id: i64, author: i64) -> Arc<MessageRow> {
    Arc::new(MessageRow {
        poll: None,
        forward: None,
        key: key(id),
        channel: W.0,
        author: UserId::new(author).unwrap(),
        author_name: Arc::from("someone"),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::from("text"),
        rich: rich_of("text"),
        timestamp: Arc::from("2026-12-16T18:00:00Z"),
        edited_at: None,
        attachments: Default::default(),
        link_cards: Default::default(),
        client_message_id: None,
        mentions: Default::default(),
        reply: None,
        reactions: Arc::default(),
        pinned: false,
        thread: None,
        group_event: None,
        call: None,
        sticker: None,
        state: RowState::Delivered,
    })
}

fn send(w: &mut MessageWindow, kind: DeltaKind) {
    w.apply(&Delta {
        session_id: SessionId::new(1).unwrap(),
        rev: Rev(1),
        kind,
    });
}

fn append(w: &mut MessageWindow, rows: Vec<Arc<MessageRow>>) {
    send(w, DeltaKind::MessagesAppended { window: W, rows });
}

/// A window with messages 10, 11, ... by `authors`; [`SPAM`] is blocked.
fn win(authors: &[i64]) -> MessageWindow {
    let mut w = MessageWindow::new(W, TimeZone::UTC);
    w.set_blocked(&[UserId::new(SPAM).unwrap()]);
    append(
        &mut w,
        (10..).zip(authors).map(|(i, a)| msg(i, *a)).collect(),
    );
    w.take_changes();
    w
}

fn folds(w: &MessageWindow) -> Vec<Fold> {
    (0..w.len()).map(|i| w.fold_at(i)).collect()
}

const HIDDEN: Fold = Fold::Hidden;
const PLAIN: Fold = Fold::None;

fn head(count: usize, open: bool) -> Fold {
    Fold::Head { count, open }
}

#[test]
fn blocked_messages_in_a_row_fold_into_one_line() {
    let mut w = win(&[7, SPAM, SPAM, 7, SPAM]);
    let folded = [PLAIN, head(2, false), HIDDEN, PLAIN, head(1, false)];
    assert_eq!(folds(&w), folded);
    assert!(w.toggle_run(key(11)));
    assert_eq!(
        folds(&w),
        [PLAIN, head(2, true), PLAIN, PLAIN, head(1, false)]
    );
    assert_eq!(w.take_changes(), [ListChange::Changed { range: 1..3 }]);
    assert!(w.toggle_run(key(11)));
    assert_eq!(folds(&w), folded);
    assert!(!w.toggle_run(key(10)), "no run there");
}

#[test]
fn a_folded_row_is_stood_for_by_its_line() {
    let mut w = win(&[7, SPAM, SPAM, SPAM, 7, SPAM, SPAM]);
    assert_eq!([0, 1, 3, 4, 6].map(|i| w.drawn_row(i)), [0, 1, 1, 4, 5]);
    assert_eq!(
        [0, 1, 4, 5].map(|i| w.next_drawn(i)),
        [Some(1), Some(4), Some(5), None]
    );
    w.toggle_run(key(11));
    assert_eq!((w.drawn_row(3), w.next_drawn(1)), (3, Some(2)));
}

#[test]
fn a_shown_run_takes_new_rows_in_at_both_ends() {
    let mut w = win(&[SPAM]);
    w.toggle_run(key(10));
    append(&mut w, vec![msg(20, SPAM)]);
    send(
        &mut w,
        DeltaKind::MessagesPrepended {
            window: W,
            rows: vec![msg(1, 7), msg(2, SPAM)],
        },
    );
    assert_eq!(folds(&w), [PLAIN, head(3, true), PLAIN, PLAIN]);
}

#[test]
fn the_row_after_a_removed_head_takes_its_place() {
    let mut w = win(&[7, SPAM, SPAM]);
    send(
        &mut w,
        DeltaKind::MessageRemoved {
            window: W,
            key: key(11),
        },
    );
    assert_eq!(folds(&w), [PLAIN, head(1, false)]);
    assert!(
        w.take_changes()
            .contains(&ListChange::Changed { range: 1..2 }),
        "it was drawn with no height"
    );
}

#[test]
fn a_run_stops_at_the_new_line_and_at_a_record_of_the_server() {
    let mut w = win(&[SPAM, SPAM, SPAM]);
    assert!(w.set_new_line(MessageId::new(11)));
    assert_eq!(folds(&w), [head(1, false), head(2, false), HIDDEN]);
    assert!(w.set_new_line(None));
    assert_eq!(folds(&w), [head(3, false), HIDDEN, HIDDEN]);

    let mut pin = (*msg(20, SPAM)).clone();
    pin.kind = Some(MessageKind::Known(ChatMessageKind::GroupRename));
    append(&mut w, vec![Arc::new(pin), msg(21, SPAM)]);
    assert_eq!(folds(&w)[3..], [PLAIN, head(1, false)]);
}

#[test]
fn a_jump_shows_the_run_it_lands_in() {
    let mut w = win(&[SPAM, SPAM, 7]);
    let jump = |message| DeltaKind::JumpTarget {
        window: W,
        message: MessageId::new(message).unwrap(),
        landing: JumpLanding::Found,
    };
    send(&mut w, jump(12));
    assert_eq!(folds(&w), [head(2, false), HIDDEN, PLAIN]);
    send(&mut w, jump(11));
    assert_eq!(folds(&w), [head(2, true), PLAIN, PLAIN]);
}

#[test]
fn blocking_and_unblocking_changes_the_loaded_rows() {
    let mut w = win(&[7, SPAM, 7]);
    w.toggle_run(key(11));
    assert!(w.set_blocked(&[]));
    assert_eq!(folds(&w), [PLAIN; 3]);
    assert_eq!(
        w.take_changes().last(),
        Some(&ListChange::Changed { range: 0..3 })
    );
    assert!(w.set_blocked(&[UserId::new(SPAM).unwrap()]));
    assert_eq!(
        folds(&w)[1],
        head(1, false),
        "folded again, not still shown"
    );
    assert!(!w.set_blocked(&[UserId::new(SPAM).unwrap()]));
}

proptest! {
    /// Every blocked row is counted by exactly one line, whatever came
    /// and went, and a run is shown as a whole.
    #[test]
    fn lines_count_every_blocked_row_once(
        authors in proptest::collection::vec(prop_oneof![Just(7i64), Just(SPAM)], 1..20),
        steps in proptest::collection::vec((0u8..4, 0usize..24), 0..20),
    ) {
        let mut w = win(&authors);
        let mut next = 100;
        for (step, at) in steps {
            let hit = w.rows.get(at).map(|r| r.row.key);
            match (step, hit) {
                (0, Some(k)) => { w.toggle_run(k); }
                (1, Some(k)) => send(&mut w, DeltaKind::MessageRemoved { window: W, key: k }),
                (2, Some(k)) => { w.set_new_line(match k { MessageKey::Server(id) => Some(id), _ => None }); }
                _ => { append(&mut w, vec![msg(next, if at % 2 == 0 { SPAM } else { 7 })]); next += 1; }
            }
            let blocked = w.rows.iter().filter(|r| r.blocked).count();
            let mut counted = 0;
            let mut ix = 0;
            while ix < w.len() {
                if let Fold::Head { count, open } = w.fold_at(ix) {
                    counted += count;
                    for i in ix + 1..ix + count {
                        prop_assert_eq!(w.fold_at(i), if open { PLAIN } else { HIDDEN });
                    }
                }
                ix += 1;
            }
            prop_assert_eq!(counted, blocked);
        }
    }
}
