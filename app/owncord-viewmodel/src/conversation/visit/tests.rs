//! Tests of `visit`.

use jiff::tz::TimeZone;
use owncord_client::types::{Delta, DeltaKind, JumpLanding, Rev, SessionId, WindowKey};

use super::*;
use crate::fixtures;

fn window(rows: usize, older: HistoryEdge, newer: HistoryEdge, stale: bool) -> MessageWindow {
    let key = WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
    let mut w = MessageWindow::new(key, TimeZone::UTC);
    put(&mut w, rows, older, newer, stale);
    w
}

fn put(w: &mut MessageWindow, rows: usize, older: HistoryEdge, newer: HistoryEdge, stale: bool) {
    let window = w.key();
    let kinds = [
        DeltaKind::WindowSnapshot {
            window,
            rev: Rev(1),
            rows: fixtures::messages(fixtures::GENERAL, rows),
            stale,
        },
        DeltaKind::HistoryChanged {
            window,
            older,
            newer,
        },
    ];
    for kind in kinds {
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind,
        });
    }
}

fn id(w: &MessageWindow, ix: usize) -> MessageId {
    w.rows()[ix].row.server_id().unwrap()
}

fn unread(count: u32, last_read: Option<MessageId>) -> UnreadRow {
    let mut r = UnreadRow::default();
    r.unread = count;
    r.last_read = last_read;
    r
}

const END: HistoryEdge = HistoryEdge::End;
const MORE: HistoryEdge = HistoryEdge::More;

#[test]
fn a_visit_opens_at_the_first_unread_message_and_the_line_stays() {
    let w = window(6, END, END, false);
    let mut v = Visit::new();
    v.counters(unread(2, Some(id(&w, 3))));
    assert_eq!(v.bar(), None, "not placed yet");
    let line = id(&w, 4);
    assert_eq!(
        v.follow(&w, None),
        Some(OpenAt::Line(MessageKey::Server(line)))
    );
    let bar = v.bar().unwrap();
    assert_eq!((bar.count, bar.since), (2, w.rows()[4].local_time));
    // Reading the channel moves the pointer; the visit keeps its own.
    v.counters(unread(0, Some(id(&w, 5))));
    v.set_at_end(true);
    assert_eq!(v.follow(&w, None), None, "answered once");
    assert_eq!((v.line(), v.bar()), (Some(line), None));
}

/// Without a read pointer (a direct message opened again) the line goes
/// above the last unread messages, not above everything loaded, and it
/// stays there while older pages load.
#[test]
fn without_a_pointer_the_line_is_counted_from_the_end() {
    let mut w = window(6, MORE, END, false);
    let mut v = Visit::new();
    v.counters(unread(1, None));
    let line = id(&w, 5);
    let at = OpenAt::Line(MessageKey::Server(line));
    assert_eq!(v.follow(&w, None), Some(at));
    put(&mut w, 9, END, END, false);
    assert_eq!(v.follow(&w, None), None);
    assert_eq!(v.line(), Some(line));

    // More unread than loaded: above everything.
    let w = window(4, MORE, END, false);
    let mut v = Visit::new();
    v.counters(unread(30, None));
    let at = OpenAt::Line(MessageKey::Server(id(&w, 0)));
    assert_eq!(v.follow(&w, None), Some(at));
}

/// A window painted from an earlier visit holds nothing unread yet: the
/// visit waits for the fresh rows instead of opening at the end.
#[test]
fn a_stale_window_waits_for_its_fresh_rows() {
    let mut w = window(4, END, END, true);
    let mut v = Visit::new();
    v.counters(unread(2, Some(id(&w, 3))));
    assert_eq!(v.follow(&w, None), None);
    assert!(!v.placed());
    put(&mut w, 6, END, END, false);
    let line = MessageKey::Server(id(&w, 4));
    assert_eq!(v.follow(&w, None), Some(OpenAt::Line(line)));
}

#[test]
fn nothing_unread_opens_at_the_end_and_later_arrivals_get_no_line() {
    let mut w = window(4, END, END, true);
    let mut v = Visit::new();
    v.counters(unread(0, Some(id(&w, 3))));
    assert_eq!(v.follow(&w, None), Some(OpenAt::End));
    put(&mut w, 6, END, END, false);
    assert_eq!((v.follow(&w, None), v.line()), (None, None));
    // Unread, but deleted since.
    let mut v = Visit::new();
    v.counters(unread(1, Some(id(&w, 5))));
    assert_eq!(v.follow(&w, None), Some(OpenAt::End));
    put(&mut w, 8, END, END, false);
    v.follow(&w, None);
    assert_eq!((v.line(), v.bar()), (None, None));
    // An empty conversation is placed too.
    let mut v = Visit::new();
    assert_eq!(v.follow(&window(0, MORE, END, false), None), None);
    let empty = window(0, END, END, false);
    assert_eq!(v.follow(&empty, None), Some(OpenAt::End));
}

/// A jump into a conversation with something unread wins over the NEW
/// line, which stays where it belongs.
#[test]
fn a_jump_places_the_conversation_and_keeps_the_line() {
    let mut w = window(6, END, END, false);
    let target = id(&w, 1);
    w.apply(&Delta {
        session_id: SessionId::new(1).unwrap(),
        rev: Rev(2),
        kind: DeltaKind::JumpTarget {
            window: w.key(),
            message: target,
            landing: JumpLanding::Found,
        },
    });
    let mut v = Visit::new();
    v.counters(unread(2, Some(id(&w, 3))));
    assert_eq!(v.follow(&w, None), Some(OpenAt::Jump));
    assert_eq!(v.line(), Some(id(&w, 4)));
    assert_eq!(v.follow(&w, None), None);
}

/// A jump far above what is unread: the line and the bar come with the
/// newest messages. Edge case: without a read pointer the line is counted
/// back from the end, which old history does not hold.
#[test]
fn the_line_shows_when_the_reader_comes_back_from_a_jump() {
    for known in [true, false] {
        let mut w = window(3, MORE, MORE, false);
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(2),
            kind: DeltaKind::JumpTarget {
                window: w.key(),
                message: id(&w, 1),
                landing: JumpLanding::Found,
            },
        });
        let all = window(8, MORE, END, false);
        let mut v = Visit::new();
        v.counters(unread(3, known.then(|| id(&all, 4))));
        assert_eq!(v.follow(&w, None), Some(OpenAt::Jump));
        v.set_at_end(true);
        assert_eq!((v.line(), v.bar()), (None, None));
        v.set_at_end(false);

        put(&mut w, 8, MORE, END, false);
        assert_eq!(v.follow(&w, None), None);
        assert_eq!(v.line(), Some(id(&w, 5)), "pointer known: {known}");
        assert_eq!(v.bar().map(|b| b.count), Some(3));
    }
}

/// Mark Unread moves the line and the bar at once. Edge case: a refusal
/// brings the earlier ones back, an answer to an older one does nothing.
#[test]
fn mark_unread_moves_the_line_until_it_is_refused() {
    let w = window(8, MORE, END, false);
    let mut v = Visit::new();
    v.counters(unread(1, Some(id(&w, 6))));
    v.follow(&w, None);
    v.set_at_end(true);
    assert_eq!((v.line(), v.bar()), (Some(id(&w, 7)), None));

    let mark = |v: &mut Visit, ix| {
        v.mark_unread(id(&w, ix));
        assert_eq!(v.follow(&w, None), None);
    };
    mark(&mut v, 2);
    assert_eq!(v.line(), Some(id(&w, 2)));
    assert_eq!(v.bar().map(|b| b.count), Some(6));
    // The NEW line's count stays after the bar is closed.
    v.dismiss();
    assert_eq!((v.bar(), v.opened_unread()), (None, 6));
    v.marked_unread(id(&w, 5), false);
    v.follow(&w, None);
    assert_eq!(v.line(), Some(id(&w, 2)));
    v.marked_unread(id(&w, 2), false);
    v.follow(&w, None);
    assert_eq!((v.line(), v.bar()), (Some(id(&w, 7)), None));

    mark(&mut v, 4);
    v.marked_unread(id(&w, 4), true);
    v.marked_unread(id(&w, 4), false);
    v.follow(&w, None);
    assert_eq!(v.line(), Some(id(&w, 4)));
    assert_eq!(v.bar().map(|b| b.count), Some(4));
}

/// In old history the count waits for the newest messages.
#[test]
fn a_message_marked_in_old_history_is_counted_when_all_are_here() {
    let mut w = window(3, MORE, END, false);
    let mut v = Visit::new();
    v.follow(&w, None);
    put(&mut w, 3, MORE, MORE, false);
    v.mark_unread(id(&w, 1));
    v.follow(&w, None);
    assert_eq!(v.bar(), None);
    put(&mut w, 8, MORE, END, false);
    v.follow(&w, None);
    assert_eq!(v.line(), Some(id(&w, 1)));
    assert_eq!(v.bar().map(|b| b.count), Some(7));
}

#[test]
fn at_the_servers_cap_the_bar_names_no_time() {
    let w = window(6, MORE, END, false);
    let mut v = Visit::new();
    v.counters(unread(100, None));
    v.follow(&w, None);
    assert_eq!(
        v.bar(),
        Some(UnreadBar {
            count: 100,
            since: None
        })
    );
}

#[test]
fn arrivals_below_the_reader_are_counted_without_the_viewers_own() {
    let mut w = window(4, END, END, false);
    let mut v = Visit::new();
    v.follow(&w, None);
    v.set_at_end(true);
    v.follow(&w, None);
    v.set_at_end(false);
    put(&mut w, 9, END, END, false);
    let me = w.rows()[6].row.author;
    let mine = w.rows()[4..].iter().filter(|r| r.row.author == me).count();
    v.follow(&w, Some(me));
    assert_eq!(v.below() as usize, 5 - mine);
    // Deep in history nothing counts as new, and no bar shows.
    put(&mut w, 9, END, MORE, false);
    v.follow(&w, Some(me));
    assert_eq!((v.below(), v.attached()), (0, false));
    put(&mut w, 9, END, END, false);
    v.set_at_end(true);
    v.follow(&w, Some(me));
    assert_eq!(v.below(), 0);
}
