//! The NEW line, the unread bar and the back-to-newest button (UI-51).

use std::time::Duration;

use gpui::{ScrollDelta, ScrollEvent, point};
use owncord_client::types::{DeltaGroup, DeltaKind, HistoryEdge, Rev, UnreadRow, UserId};

use super::*;

struct Rig {
    shell: Entity<ServerShell>,
    sent: Rc<Sent>,
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
    rev: u64,
}

/// `general` with `rows` messages, the last `unread` of them unread, in a
/// window that has the focus.
fn open(cx: &mut TestAppContext, rows: usize, unread: u32) -> Rig {
    open_after(cx, rows, unread, Vec::new())
}

/// As [`open`], with `kinds` applied before the window opens.
fn open_after(cx: &mut TestAppContext, rows: usize, unread: u32, kinds: Vec<DeltaKind>) -> Rig {
    owncord_ui::testing::init(cx);
    cx.update(feat_chat::actions::bind_keys);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, session(), rows, cx);
        let read = i64::try_from(rows).unwrap() - i64::from(unread);
        m.update(cx, |m, cx| {
            m.navigator
                .update(cx, |n, _| assert!(n.set_window_focused(true)));
            m.apply_group(counters(2, 1, unread, read), cx);
            m.apply_group(DeltaGroup::new(session(), Rev(2), kinds), cx);
        });
        m
    });
    let sent = Rc::new(Sent::default());
    let (m, chat) = (models.clone(), Chat(Rc::clone(&sent)));
    let (shell, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
        });
    vcx.run_until_parked();
    Rig {
        shell,
        sent,
        vcx,
        models,
        rev: 2,
    }
}

fn id(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
}

fn counters(rev: u64, channel: i64, unread: u32, read: i64) -> DeltaGroup {
    let mut row = UnreadRow::default();
    row.unread = unread;
    row.last_read = MessageId::new(read);
    let kind = DeltaKind::UnreadChanged {
        channel: ch(channel),
        unread: row,
    };
    DeltaGroup::new(session(), Rev(rev), vec![kind])
}

impl Rig {
    fn apply(&mut self, kinds: Vec<DeltaKind>) {
        self.rev += 1;
        let group = DeltaGroup::new(session(), Rev(self.rev), kinds);
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.vcx.run_until_parked();
    }

    fn append(&mut self, from: usize, to: usize) {
        let rows = fixtures::messages(fixtures::GENERAL, to)[from..].to_vec();
        self.apply(vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(1)),
            rows,
        }]);
    }

    fn line(&mut self) -> Option<MessageId> {
        self.vcx.update(|_, cx| self.shell.read(cx).new_line(cx))
    }

    fn bar(&mut self) -> Option<String> {
        self.vcx
            .update(|_, cx| self.shell.read(cx).unread_bar_text(cx))
            .map(|s| s.to_string())
    }

    fn reading(&mut self) -> bool {
        self.vcx
            .update(|_, cx| self.models.read(cx).navigator.read(cx).main_at_bottom())
    }

    fn shows(&mut self, name: &'static str) -> bool {
        self.vcx.debug_bounds(name).is_some()
    }

    fn wheel(&mut self, dy: f32) {
        let position = bounds(&mut self.vcx, "main-pane").center();
        self.vcx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.vcx.run_until_parked();
    }

    fn wait(&mut self, time: Duration) {
        self.vcx.executor().advance_clock(time);
        self.vcx.run_until_parked();
    }
}

/// A channel with a screenful of unread messages opens at the first of
/// them, right under the bar; Mark as read goes to the newest, which reads
/// the channel, and the line stays for the visit.
#[gpui::test]
fn a_channel_opens_at_the_new_line_and_mark_as_read_ends_the_bar(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 40);
    assert_eq!(r.line(), Some(id(41)));
    let bar = r.bar().expect("shown");
    assert!(bar.starts_with("40 new messages since "), "{bar}");
    assert!(!r.reading(), "nothing is read by opening");
    let under = bounds(&mut r.vcx, "unread-bar").bottom();
    let line = bounds(&mut r.vcx, "new-line").top();
    assert!(line >= under && line - under < px(40.), "{line} {under}");
    assert!(r.shows("to-newest") && !r.shows("to-newest-count"));

    click(&mut r.vcx, "unread-mark-read");
    assert_eq!((r.bar(), r.line()), (None, Some(id(41))));
    assert!(r.reading());
    assert!(!r.shows("to-newest"));
}

/// The first unread message is in the middle of a blocked person's: the line
/// cuts them in two, and the channel opens at it as at any other.
#[gpui::test]
fn a_channel_opens_at_the_new_line_among_folded_messages(cx: &mut TestAppContext) {
    let blocked = UserId::new(9).unwrap();
    let from = |first, last| {
        let mut rows = fixtures::messages(fixtures::GENERAL, 80).to_vec();
        for row in rows.iter_mut().skip(first).take(last - first) {
            std::sync::Arc::make_mut(row).author = blocked;
        }
        vec![
            DeltaKind::BlocksChanged {
                users: std::sync::Arc::from([blocked]),
            },
            DeltaKind::WindowSnapshot {
                window: WindowKey(ch(1)),
                rev: Rev(2),
                rows: rows.into(),
                stale: false,
            },
        ]
    };
    let mut r = open_after(cx, 80, 40, from(35, 45));
    assert_eq!(r.line(), Some(id(41)));
    let under = bounds(&mut r.vcx, "unread-bar").bottom();
    let line = bounds(&mut r.vcx, "new-line").top();
    assert!(line >= under && line - under < px(40.), "{line} {under}");

    // Nothing but folded messages after it.
    let mut r = open_after(cx, 80, 40, from(35, 80));
    assert_eq!(r.line(), Some(id(41)));
    assert!(r.shows("new-line"));
}

/// Unread messages that all fit are read by opening: no bar, no button,
/// only the line.
#[gpui::test]
fn a_few_unread_messages_are_read_at_once(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 2);
    assert_eq!((r.line(), r.bar()), (Some(id(79)), None));
    assert!(r.shows("new-line") && r.reading());
    assert!(!r.shows("to-newest"));
}

/// Scrolling through unread messages reads as far as was seen, at most one
/// mark a second, and only while the window has the focus.
#[gpui::test]
fn scrolling_reads_as_far_as_it_was_seen(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 40);
    r.wait(Duration::from_secs(1));
    let first = r
        .sent
        .seen_reads
        .borrow()
        .last()
        .copied()
        .expect("what it opened at");
    assert!(first.0 == ch(1) && first.1 > id(41) && first.1 < id(80));
    r.vcx.update(|_, cx| {
        let nav = r.models.read(cx).navigator.clone();
        nav.update(cx, |n, cx| {
            n.set_window_focused(false);
            cx.notify();
        });
    });
    r.wheel(-120.);
    r.wheel(-120.);
    r.wait(Duration::from_secs(5));
    assert_eq!(r.sent.seen_reads.borrow().len(), 1, "nobody looks");
    r.vcx.update(|_, cx| {
        let nav = r.models.read(cx).navigator.clone();
        nav.update(cx, |n, cx| {
            n.set_window_focused(true);
            cx.notify();
        });
    });
    r.wait(Duration::from_secs(1));
    let marks = r.sent.seen_reads.borrow().clone();
    assert_eq!(marks.len(), 2, "one mark for both scrolls");
    assert!(marks[1].1 > first.1);
}

/// The row at the middle of the main pane.
fn place(r: &mut Rig) -> usize {
    let row = (0..80).find(|ix| {
        let name = Box::leak(format!("message-row-{ix}").into_boxed_str());
        let pane = bounds(&mut r.vcx, "main-pane");
        r.vcx
            .debug_bounds(name)
            .is_some_and(|b| b.top() > pane.center().y)
    });
    row.expect("a row in view")
}

/// A reader who left in the middle of old messages comes back to the same
/// place; with something new the channel opens at the line instead.
#[gpui::test]
fn a_channel_opens_where_the_reader_left_it(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    assert!(r.reading());
    r.wheel(900.);
    assert!(!r.reading());
    let before = place(&mut r);
    assert!(before < 70);
    r.vcx.simulate_keystrokes("alt-down");
    r.vcx.simulate_keystrokes("alt-up");
    assert_eq!(place(&mut r), before);
    assert!(!r.reading());

    r.vcx.simulate_keystrokes("alt-down");
    r.append(80, 120);
    let group = counters(90, 1, 40, 80);
    r.vcx
        .update(|_, cx| r.models.update(cx, |m, cx| m.apply_group(group, cx)));
    r.vcx.simulate_keystrokes("alt-up");
    assert_eq!(r.line(), Some(id(81)));
}

/// Close to tray drops the window: the next one opens where the reader was.
#[gpui::test]
fn the_readers_place_outlives_a_closed_window(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    r.wheel(900.);
    let before = place(&mut r);
    assert!(before < 70);
    let (models, chat) = (r.models.clone(), Chat(Rc::clone(&r.sent)));
    let Rig {
        shell,
        mut vcx,
        rev,
        ..
    } = r;
    drop(shell);
    vcx.update(|w, _| w.remove_window());
    vcx.run_until_parked();

    let m = models.clone();
    let (shell, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| ServerShell::new(m, Rc::new(chat), w, cx))
        });
    vcx.run_until_parked();
    let sent = Rc::default();
    let mut r = Rig {
        shell,
        sent,
        vcx,
        models,
        rev,
    };
    assert_eq!(place(&mut r), before);
    assert!(!r.reading());
}

/// Mark Unread moves the line and the bar to that message at once. Edge
/// case: the server refuses, and both go back.
#[gpui::test]
fn mark_unread_shows_the_line_above_that_message(cx: &mut TestAppContext) {
    use owncord_client::types::ActionOutcome;

    let mut r = open(cx, 80, 0);
    assert_eq!((r.line(), r.bar()), (None, None));
    let mark = |r: &mut Rig| {
        right_click(&mut r.vcx, "message-row-77");
        r.vcx.simulate_keystrokes("u");
        r.vcx.run_until_parked();
    };
    r.sent.thread_outcome.set(Some(ActionOutcome::NotSent));
    mark(&mut r);
    assert_eq!((r.line(), r.bar()), (None, None));

    r.sent.thread_outcome.set(None);
    mark(&mut r);
    assert_eq!(r.line(), Some(id(78)));
    assert!(r.bar().expect("shown").starts_with("3 new messages since "));
    assert!(r.shows("new-line"));
    click(&mut r.vcx, "unread-mark-read");
    assert_eq!((r.line(), r.bar()), (Some(id(78)), None));
    let told = r.sent.marks_read.borrow().clone();
    assert_eq!(told, [vec![ch(1)]], "the counters are not here yet");

    // The viewer writes, or reads it on another device.
    mark(&mut r);
    assert!(r.bar().is_some());
    for (unread, read, shown) in [(3, 77, true), (0, 80, false)] {
        let kinds = counters(1, 1, unread, read).deltas.into_iter();
        r.apply(kinds.map(|d| d.kind).collect());
        assert_eq!(r.bar().is_some(), shown);
    }
}

/// Edge case: the counters come before the answer to Mark Unread. The bar
/// still goes once they say that everything is read again.
#[gpui::test]
fn counters_ahead_of_the_answer_to_mark_unread_keep_no_bar(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    r.sent.action_wait.set(Duration::from_secs(1));
    right_click(&mut r.vcx, "message-row-77");
    r.vcx.simulate_keystrokes("u");
    r.vcx.run_until_parked();
    for (unread, read, shown) in [(3, 77, true), (0, 80, false)] {
        let kinds = counters(1, 1, unread, read).deltas.into_iter();
        r.apply(kinds.map(|d| d.kind).collect());
        r.wait(Duration::from_secs(2));
        assert_eq!(r.bar().is_some(), shown);
    }
}

/// The count turns red when one of the messages below mentions the viewer.
#[gpui::test]
fn the_count_says_that_a_message_below_mentions_the_viewer(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    r.wheel(900.);
    let mut row =
        owncord_client::types::MessageRow::clone(&fixtures::messages(fixtures::GENERAL, 81)[80]);
    row.author = UserId::new(2).unwrap();
    row.mentions.users = std::sync::Arc::from([UserId::new(1).unwrap()]);
    r.apply(vec![DeltaKind::MessagesAppended {
        window: WindowKey(ch(1)),
        rows: vec![std::sync::Arc::new(row)],
    }]);
    assert!(r.shows("to-newest-mentions") && !r.shows("to-newest-count"));
}

/// What arrives below a reader counts on the button; pressing it goes to
/// the end. The viewer's own send does that too, and Escape.
#[gpui::test]
fn the_button_counts_arrivals_and_goes_back(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    r.wheel(900.);
    assert!(r.shows("to-newest") && !r.shows("to-newest-count"));
    r.append(80, 83);
    assert!(r.shows("to-newest-count"));
    click(&mut r.vcx, "to-newest");
    assert!(r.reading() && !r.shows("to-newest"));

    r.wheel(900.);
    assert!(!r.shows("to-newest-count"), "counted from here again");
    r.vcx.simulate_input("hi");
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert!(r.reading(), "the viewer's own message shows");

    r.wheel(900.);
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    assert!(r.reading());
}

/// A conversation marked unread while it shows its end: Escape reads it,
/// and nothing seen before the mark is sent as read.
#[gpui::test]
fn escape_reads_a_conversation_marked_unread(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    r.vcx.simulate_keystrokes("escape");
    assert!(r.sent.marks_read.borrow().is_empty(), "nothing is unread");
    right_click(&mut r.vcx, "message-row-75");
    r.vcx.simulate_keystrokes("u");
    r.vcx.run_until_parked();
    assert_eq!(r.sent.actions.borrow().len(), 1);
    r.sent.seen_reads.borrow_mut().clear();
    r.apply(
        counters(0, 1, 5, 75)
            .deltas
            .into_iter()
            .map(|d| d.kind)
            .collect(),
    );
    r.wait(Duration::from_secs(5));
    assert!(r.sent.seen_reads.borrow().is_empty());
    r.vcx.simulate_keystrokes("escape");
    r.vcx.run_until_parked();
    assert_eq!(*r.sent.marks_read.borrow(), [vec![ch(1)]]);
}

/// A conversation marked unread stays so when the reader scrolls on and
/// leaves at once.
#[gpui::test]
fn scrolling_on_keeps_a_conversation_marked_unread(cx: &mut TestAppContext) {
    for marks in [false, true] {
        let mut r = open(cx, 80, 40);
        r.wait(Duration::from_secs(5));
        r.sent.seen_reads.borrow_mut().clear();
        if marks {
            let row = (40..80).find(|ix| {
                let name = Box::leak(format!("message-row-{ix}").into_boxed_str());
                r.vcx.debug_bounds(name).is_some()
            });
            let row = format!("message-row-{}", row.expect("a row in view") + 1);
            right_click(&mut r.vcx, Box::leak(row.into_boxed_str()));
            r.vcx.simulate_keystrokes("u");
            r.vcx.run_until_parked();
            assert_eq!(r.sent.actions.borrow().len(), 1);
        }
        r.wheel(-300.);
        r.vcx.simulate_keystrokes("alt-down");
        r.wait(Duration::from_secs(5));
        assert_eq!(r.sent.seen_reads.borrow().is_empty(), marks);
    }
}

/// Deep in history the bottom of the list is not now: a pill says so, and
/// asks for the newest messages.
#[gpui::test]
fn old_history_offers_the_present(cx: &mut TestAppContext) {
    let mut r = open(cx, 80, 0);
    assert!(!r.shows("jump-present"));
    r.apply(vec![DeltaKind::HistoryChanged {
        window: WindowKey(ch(1)),
        older: HistoryEdge::More,
        newer: HistoryEdge::More,
    }]);
    assert!(!r.reading());
    click(&mut r.vcx, "jump-present");
    assert_eq!(r.sent.paging.borrow().last(), Some(&("present", ch(1))));
}
