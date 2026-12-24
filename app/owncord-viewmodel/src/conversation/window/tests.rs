//! Tests of `message_window`.

use owncord_client::types::{Byline, ChannelId, MessageId, RowState, UserId, rich_of};
use proptest::prelude::*;

use super::*;
use owncord_client::types::{Delta, DeltaKind};

const W: WindowKey = WindowKey(match ChannelId::new(1) {
    Some(c) => c,
    None => panic!(),
});

fn sid(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn msg(id: i64, author: i64, minute: u32) -> Arc<MessageRow> {
    Arc::new(MessageRow {
        key: MessageKey::Server(MessageId::new(id).unwrap()),
        channel: W.0,
        author: UserId::new(author).unwrap(),
        author_name: Arc::from(format!("user{author}")),
        byline: Byline::Member,
        author_avatar: None,
        kind: None,
        content: Arc::from(format!("m{id}")),
        rich: rich_of(&format!("m{id}")),
        timestamp: Arc::from(format!("2026-12-16T18:{minute:02}:00Z")),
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
        poll: None,
        forward: None,
        state: RowState::Delivered,
    })
}

fn d(kind: DeltaKind) -> Delta {
    Delta {
        session_id: sid(1),
        rev: Rev(1),
        kind,
    }
}

fn win() -> MessageWindow {
    MessageWindow::new(W, TimeZone::UTC)
}

/// Replays recorded changes onto a list of keys the way `ListState`
/// splices item counts, and checks it matches the window.
fn replay(model: &mut Vec<Option<MessageKey>>, w: &mut MessageWindow) {
    for c in w.take_changes() {
        match c {
            ListChange::Reset { count } => *model = vec![None; count],
            ListChange::Splice { range, count } => {
                model.splice(range, std::iter::repeat_n(None, count));
            }
            ListChange::Changed { range } => assert!(range.end <= model.len()),
        }
    }
    assert_eq!(model.len(), w.len());
}

/// A window goes on without a list while the app is in its tray: the
/// record of changes stays small, and the next list can still follow it.
#[test]
fn a_window_no_list_shows_keeps_no_endless_record() {
    let mut w = win();
    let mut model = Vec::new();
    for id in 1..=20_000 {
        let rows = vec![msg(id, id % 3 + 1, 0)];
        w.apply(&d(DeltaKind::MessagesAppended { window: W, rows }));
        if w.len() > 50 {
            let keys = w.rows()[..1].iter().map(|r| r.row.key).collect();
            w.apply(&d(DeltaKind::MessagesUnloaded { window: W, keys }));
        }
    }
    assert!(w.changes.len() <= 1000, "{}", w.changes.len());
    replay(&mut model, &mut w);
    assert_eq!(model.len(), 50);
}

#[test]
fn appends_group_by_author_and_time() {
    let mut w = win();
    assert!(w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), msg(2, 7, 3), msg(3, 8, 4), msg(4, 8, 20)],
    })));
    let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
    assert_eq!(starts, [true, false, true, true]);
    let t = w.rows()[0].local_time.unwrap();
    assert_eq!((t.hour(), t.minute()), (18, 0));
    assert_eq!(
        w.take_changes(),
        vec![ListChange::Splice {
            range: 0..0,
            count: 4
        }]
    );
}

#[test]
fn a_row_written_from_a_kind_is_a_line_of_its_own() {
    use owncord_client::types::{ChatMessageKind, MessageKind};
    let mut w = win();
    let mut event = (*msg(2, 7, 1)).clone();
    event.kind = Some(MessageKind::Known(ChatMessageKind::GroupRename));
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), Arc::new(event), msg(3, 7, 2)],
    }));
    let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
    assert_eq!(
        starts,
        [true, true, true],
        "same author, a minute apart, and still three groups"
    );
}

fn at(id: i64, author: i64, ts: &str) -> Arc<MessageRow> {
    let mut r = (*msg(id, author, 0)).clone();
    r.timestamp = Arc::from(ts);
    Arc::new(r)
}

#[test]
fn another_time_zone_moves_the_days() {
    let mut w = MessageWindow::new(W, TimeZone::fixed(jiff::tz::offset(1)));
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![
            at(12, 7, "2026-12-16T22:58:00Z"),
            at(13, 7, "2026-12-16T23:01:00Z"),
        ],
    }));
    let days = |w: &MessageWindow| -> Vec<_> {
        let day = |r: &WindowRow| (r.starts_day, r.local_time.unwrap().day());
        w.rows().iter().map(day).collect()
    };
    assert_eq!(days(&w), [(true, 16), (true, 17)]);
    w.take_changes();
    w.set_tz(&TimeZone::UTC);
    assert_eq!(days(&w), [(true, 16), (false, 16)]);
    assert_eq!(w.take_changes(), [ListChange::Changed { range: 0..2 }]);
}

#[test]
fn a_new_local_day_gets_a_divider_and_a_new_group() {
    let tz = TimeZone::fixed(jiff::tz::offset(1));
    let mut w = MessageWindow::new(W, tz);
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![
            at(11, 7, "2026-12-16T22:55:00Z"),
            at(12, 7, "2026-12-16T22:58:00Z"),
            at(13, 7, "2026-12-16T23:01:00Z"),
        ],
    }));
    let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
    let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
    assert_eq!(day, [true, false, true], "00:01 local is the next day");
    assert_eq!(starts, [true, false, true], "the divider breaks the group");
    w.take_changes();
    w.apply(&d(DeltaKind::MessagesPrepended {
        window: W,
        rows: vec![at(10, 7, "2026-12-16T22:52:00Z")],
    }));
    let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
    assert_eq!(day, [true, false, false, true]);
    assert_eq!(
        w.take_changes(),
        vec![
            ListChange::Splice {
                range: 0..0,
                count: 1
            },
            ListChange::Changed { range: 1..2 },
        ],
        "the old first row loses its divider in place"
    );
}

/// A message that failed yesterday stands under today's. Edge case:
/// today's rows above it go, and it heads the list.
#[test]
fn an_unsent_message_of_an_earlier_day_gets_no_divider() {
    let mut w = win();
    let days = |w: &MessageWindow| -> Vec<bool> { w.rows().iter().map(|r| r.starts_day).collect() };
    let (_, failed) = echo(9, 0);
    let mut failed = (*failed).clone();
    failed.timestamp = Arc::from("2026-12-15T10:00:00Z");
    w.apply(&d(DeltaKind::WindowSnapshot {
        window: W,
        rev: Rev(1),
        rows: Arc::from(vec![at(1, 7, "2026-12-16T10:00:00Z"), Arc::new(failed)]),
        stale: false,
    }));
    let mut model = Vec::new();
    replay(&mut model, &mut w);
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![at(2, 7, "2026-12-16T11:00:00Z")],
    }));
    assert_eq!(days(&w), [true, false, false]);
    w.apply(&d(DeltaKind::MessageRemoved {
        window: W,
        key: MessageKey::Server(MessageId::new(1).unwrap()),
    }));
    assert_eq!(days(&w), [true, true]);
    replay(&mut model, &mut w);
}

/// Edge case: the message is not among the loaded rows.
#[test]
fn a_deleted_message_is_known_as_deleted_without_its_row() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(5, 7, 0)],
    }));
    w.take_changes();
    let old = MessageId::new(1).unwrap();
    let gone = d(DeltaKind::MessageRemoved {
        window: W,
        key: MessageKey::Server(old),
    });
    assert!(w.apply(&gone), "a view that shows it hears of it");
    assert!(w.was_deleted(old) && w.take_changes().is_empty());
    assert!(!w.apply(&gone));
}

#[test]
fn a_row_without_a_time_gets_no_divider() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![at(1, 7, "garbage"), at(2, 7, "2026-12-16T10:00:00Z")],
    }));
    let day: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
    assert_eq!(day, [false, false]);
}

#[test]
fn an_append_of_a_shown_row_does_not_show_it_twice() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), msg(2, 7, 1)],
    }));
    w.take_changes();
    assert!(w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(2, 7, 1), msg(3, 7, 2)],
    })));
    assert_eq!(w.len(), 3);
    assert_eq!(
        w.take_changes(),
        vec![ListChange::Splice {
            range: 2..2,
            count: 1
        }]
    );
    assert!(!w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(3, 7, 2)],
    })));
}

#[test]
fn prepend_goes_above_and_regroups_the_old_first_row_in_place() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(10, 7, 5), msg(11, 8, 6)],
    }));
    w.take_changes();
    assert!(w.apply(&d(DeltaKind::MessagesPrepended {
        window: W,
        rows: vec![msg(3, 8, 1), msg(4, 7, 4)],
    })));
    let keys: Vec<_> = w.rows().iter().map(|r| r.row.key).collect();
    assert_eq!(
        keys,
        [3, 4, 10, 11].map(|i| MessageKey::Server(MessageId::new(i).unwrap()))
    );
    let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
    assert_eq!(starts, [true, true, false, true]);
    assert_eq!(
        w.take_changes(),
        vec![
            ListChange::Splice {
                range: 0..0,
                count: 2
            },
            ListChange::Changed { range: 2..3 },
        ]
    );
}

#[test]
fn unloading_a_run_is_one_splice_and_regroups_the_new_edge() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), msg(2, 8, 1), msg(3, 8, 2), msg(4, 8, 3)],
    }));
    w.take_changes();
    let key = |i| MessageKey::Server(MessageId::new(i).unwrap());
    assert!(w.apply(&d(DeltaKind::MessagesUnloaded {
        window: W,
        keys: vec![key(1), key(2)],
    })));
    assert_eq!(w.len(), 2);
    assert!(
        w.rows()[0].starts_group,
        "the new first row heads its group"
    );
    assert_eq!(
        w.take_changes(),
        vec![
            ListChange::Splice {
                range: 0..2,
                count: 0
            },
            ListChange::Changed { range: 0..1 },
        ]
    );
}

#[test]
fn history_edges_follow_the_deltas_and_reset_with_the_session() {
    let mut w = win();
    assert_eq!(
        (w.older(), w.newer()),
        (HistoryEdge::Loading, HistoryEdge::End)
    );
    assert!(w.apply(&d(DeltaKind::HistoryChanged {
        window: W,
        older: HistoryEdge::End,
        newer: HistoryEdge::More,
    })));
    assert!(!w.apply(&d(DeltaKind::HistoryChanged {
        window: W,
        older: HistoryEdge::End,
        newer: HistoryEdge::More,
    })));
    assert_eq!(
        (w.older(), w.newer()),
        (HistoryEdge::End, HistoryEdge::More)
    );
    let ended = Delta {
        session_id: sid(1),
        rev: Rev(2),
        kind: DeltaKind::SessionEnded,
    };
    assert!(w.apply(&ended));
    assert_eq!(
        (w.older(), w.newer()),
        (HistoryEdge::Loading, HistoryEdge::End)
    );
}

#[test]
fn a_reply_starts_its_own_group() {
    let mut w = win();
    let mut reply = (*msg(2, 7, 1)).clone();
    reply.reply = Some(Arc::new(owncord_client::types::ReplyRef {
        id: MessageId::new(1).unwrap(),
        snippet: None,
    }));
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), Arc::new(reply), msg(3, 7, 2)],
    }));
    let starts: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
    assert_eq!(starts, [true, true, false]);
}

#[test]
fn removal_regroups_the_next_row() {
    let mut w = win();
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), msg(2, 8, 1), msg(3, 7, 2)],
    }));
    w.take_changes();
    w.apply(&d(DeltaKind::MessageRemoved {
        window: W,
        key: MessageKey::Server(MessageId::new(2).unwrap()),
    }));
    assert!(!w.rows()[1].starts_group, "now follows its own author");
    assert_eq!(
        w.take_changes(),
        vec![
            ListChange::Splice {
                range: 1..2,
                count: 0
            },
            ListChange::Changed { range: 1..2 },
        ]
    );
}

#[test]
fn echo_reconciles_in_place_and_snapshot_resets() {
    let mut w = win();
    let local =
        ClientMessageId::parse("1800000000000:6f1c2b9e-3d4a-4b5c-8d6e-7f8091a2b3c4").unwrap();
    let mut echo = (*msg(9, 7, 1)).clone();
    echo.key = MessageKey::Local(local);
    echo.state = RowState::Pending;
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), Arc::new(echo)],
    }));
    assert!(w.apply(&d(DeltaKind::EchoReconciled {
        window: W,
        local,
        row: msg(9, 7, 1),
    })));
    assert_eq!(w.len(), 2);
    assert_eq!(w.rows()[1].row.state, RowState::Delivered);
    assert!(w.apply(&d(DeltaKind::WindowSnapshot {
        window: W,
        rev: Rev(5),
        rows: Arc::from(vec![msg(3, 7, 0)]),
        stale: true,
    })));
    assert!(w.is_stale());
    assert_eq!(w.len(), 1);
    assert_eq!(w.take_changes(), vec![ListChange::Reset { count: 1 }]);
    assert!(w.apply(&d(DeltaKind::WindowFreshness {
        window: W,
        stale: false
    })));
    assert!(!w.apply(&d(DeltaKind::WindowFreshness {
        window: W,
        stale: false
    })));
}

fn echo(id: i64, minute: u32) -> (ClientMessageId, Arc<MessageRow>) {
    let local =
        ClientMessageId::parse("1800000000000:6f1c2b9e-3d4a-4b5c-8d6e-7f8091a2b3c4").unwrap();
    let mut echo = (*msg(id, 7, minute)).clone();
    echo.key = MessageKey::Local(local);
    echo.state = RowState::Pending;
    (local, Arc::new(echo))
}

fn ids(w: &MessageWindow) -> Vec<Option<i64>> {
    w.rows()
        .iter()
        .map(|r| r.row.server_id().map(MessageId::get))
        .collect()
}

#[test]
fn a_confirmed_message_history_already_holds_is_shown_once() {
    let mut w = win();
    let (local, sending) = echo(2, 1);
    w.apply(&d(DeltaKind::WindowSnapshot {
        window: W,
        rev: Rev(1),
        rows: Arc::from(vec![msg(1, 7, 0), msg(2, 7, 1), sending]),
        stale: false,
    }));
    let mut model = Vec::new();
    replay(&mut model, &mut w);
    assert!(w.apply(&d(DeltaKind::EchoReconciled {
        window: W,
        local,
        row: msg(2, 7, 1),
    })));
    assert_eq!(ids(&w), [Some(1), Some(2)]);
    replay(&mut model, &mut w);
}

#[test]
fn a_retried_message_moves_below_the_ones_stored_before_it() {
    let mut w = win();
    let (local, failed) = echo(5, 1);
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0), failed, msg(3, 8, 2), msg(4, 8, 3)],
    }));
    let mut model = Vec::new();
    replay(&mut model, &mut w);
    assert!(w.apply(&d(DeltaKind::EchoReconciled {
        window: W,
        local,
        row: msg(5, 7, 4),
    })));
    assert_eq!(ids(&w), [Some(1), Some(3), Some(4), Some(5)]);
    replay(&mut model, &mut w);
}

#[test]
fn other_windows_and_sessions_are_kept_apart() {
    let mut w = win();
    let other = WindowKey(ChannelId::new(2).unwrap());
    assert!(!w.apply(&d(DeltaKind::MessagesAppended {
        window: other,
        rows: vec![msg(1, 7, 0)]
    })));
    w.apply(&d(DeltaKind::MessagesAppended {
        window: W,
        rows: vec![msg(1, 7, 0)],
    }));
    // A new session's first delta starts the window over.
    let next = Delta {
        session_id: sid(2),
        rev: Rev(1),
        kind: DeltaKind::MessagesAppended {
            window: W,
            rows: vec![msg(5, 7, 0)],
        },
    };
    assert!(w.apply(&next));
    assert_eq!(w.len(), 1);
    // The old session's barrier does not clear the new session's rows.
    let ended = Delta {
        session_id: sid(1),
        rev: Rev(9),
        kind: DeltaKind::SessionEnded,
    };
    assert!(!w.apply(&ended));
    assert_eq!(w.len(), 1);
}

#[derive(Debug, Clone)]
enum Op {
    Append(Vec<(i64, u32)>),
    Prepend(Vec<(i64, u32)>),
    Replace(usize),
    Remove(usize),
    Unload(bool, usize),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        prop::collection::vec((1i64..4, 0u32..59), 1..4).prop_map(Op::Append),
        prop::collection::vec((1i64..4, 0u32..59), 1..4).prop_map(Op::Prepend),
        (0usize..20).prop_map(Op::Replace),
        (0usize..20).prop_map(Op::Remove),
        (any::<bool>(), 0usize..6).prop_map(|(front, n)| Op::Unload(front, n)),
    ]
}

proptest! {
    /// Replaying the recorded list changes always yields the window's
    /// row count, and grouping always equals a fresh computation.
    #[test]
    fn list_changes_track_the_rows(ops in prop::collection::vec(op(), 1..30)) {
        let mut w = win();
        let mut model = Vec::new();
        let mut next = 1_000i64;
        let mut first = 1_000i64;
        for o in ops {
            match o {
                Op::Append(rows) => {
                    let rows = rows.into_iter().map(|(a, m)| { next += 1; msg(next, a, m) }).collect();
                    w.apply(&d(DeltaKind::MessagesAppended { window: W, rows }));
                }
                Op::Prepend(rows) => {
                    let mut rows: Vec<_> = rows.into_iter().map(|(a, m)| { first -= 1; msg(first, a, m) }).collect();
                    rows.reverse();
                    w.apply(&d(DeltaKind::MessagesPrepended { window: W, rows }));
                }
                Op::Replace(i) => if let Some(r) = w.rows().get(i).map(|r| r.row.clone()) {
                    let mut n = (*r).clone();
                    n.set_content("edited");
                    w.apply(&d(DeltaKind::MessageReplaced { window: W, row: Arc::new(n) }));
                },
                Op::Remove(i) => if let Some(k) = w.rows().get(i).map(|r| r.row.key) {
                    w.apply(&d(DeltaKind::MessageRemoved { window: W, key: k }));
                },
                Op::Unload(front, n) => {
                    let len = w.len();
                    let n = n.min(len);
                    let range = if front { 0..n } else { len - n..len };
                    let keys = w.rows()[range].iter().map(|r| r.row.key).collect();
                    w.apply(&d(DeltaKind::MessagesUnloaded { window: W, keys }));
                }
            }
            replay(&mut model, &mut w);
            let mut fresh = win();
            let rows: Vec<_> = w.rows().iter().map(|r| r.row.clone()).collect();
            fresh.apply(&d(DeltaKind::WindowSnapshot { window: W, rev: Rev(1), rows: Arc::from(rows), stale: false }));
            let a: Vec<bool> = w.rows().iter().map(|r| r.starts_group).collect();
            let b: Vec<bool> = fresh.rows().iter().map(|r| r.starts_group).collect();
            prop_assert_eq!(a, b);
            let a: Vec<bool> = w.rows().iter().map(|r| r.starts_day).collect();
            let b: Vec<bool> = fresh.rows().iter().map(|r| r.starts_day).collect();
            prop_assert_eq!(a, b);
        }
    }
}
