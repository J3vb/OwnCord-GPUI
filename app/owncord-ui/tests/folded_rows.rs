//! A conversation full of a blocked person's messages: the folded ones cost
//! the list nothing, and it neither chases pages nor ends at them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Render, ScrollDelta, ScrollEvent, Styled as _, TestAppContext, VisualTestContext,
    Window, div, point, px, size,
};
use owncord_client::types::{
    ChannelId, Delta, DeltaKind, HISTORY_ROWS, HistoryEdge, MessageId, MessageKey, MessageRow, Rev,
    SessionId, UserId, WindowKey,
};
use owncord_ui::{MessageList, MessageListEvent, RenderRow};
use owncord_viewmodel::{Anchor, Fold, MessageWindow, TimeZone, fixtures};

const PAGE: usize = 100;
const SPAM: i64 = 9;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(1).unwrap())
}

fn id_of(row: &MessageRow) -> i64 {
    row.server_id().unwrap().get()
}

struct Host(Entity<MessageList>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

/// A conversation on the server, and the part of it the client holds.
struct Open {
    window: Entity<MessageWindow>,
    list: Entity<MessageList>,
    all: Vec<Arc<MessageRow>>,
    held: Range<usize>,
    /// The ends the list asked for and got no answer to yet.
    asked: Rc<RefCell<Vec<MessageListEvent>>>,
    /// The newest message reported as seen.
    seen: Rc<Cell<i64>>,
    /// Rows built.
    built: Rc<Cell<usize>>,
    vcx: VisualTestContext,
}

/// `count` messages, those in `spam` by the blocked person, with the newest
/// page of them open in a window of 400 x 300.
fn open(cx: &mut TestAppContext, count: usize, spam: Range<usize>) -> Open {
    owncord_ui::testing::init(cx);
    let row = fixtures::messages(1, 1)[0].clone();
    let all: Vec<_> = (0..count)
        .map(|n| {
            let mut row = (*row).clone();
            let id = i64::try_from(n).unwrap() + 1;
            row.key = MessageKey::Server(MessageId::new(id).unwrap());
            row.author = UserId::new(if spam.contains(&n) { SPAM } else { 1 }).unwrap();
            Arc::new(row)
        })
        .collect();
    let window = cx.new(|_| MessageWindow::new(w(), TimeZone::UTC));
    let built = Rc::new(Cell::new(0));
    let (count_built, source) = (Rc::clone(&built), window.clone());
    let render_row: RenderRow = Rc::new(move |r, ix, _, cx| {
        count_built.set(count_built.get() + 1);
        let (id, fold) = (id_of(&r.row), source.read(cx).fold_at(ix));
        let row = |name: &'static str, height| {
            div()
                .debug_selector(move || format!("{name}-{id}"))
                .h(px(height))
        };
        match fold {
            Fold::Hidden => div().into_any_element(),
            Fold::Head { open: false, .. } => row("run", 24.).into_any_element(),
            _ => row("row", 20.).into_any_element(),
        }
    });
    let source = window.clone();
    let mut list = None;
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), |_, cx| {
            let l = cx.new(|cx| MessageList::new(source, render_row, cx));
            list = Some(l.clone());
            cx.new(|_| Host(l))
        });
    let list = list.unwrap();
    let asked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::new(Cell::new(0));
    let (sink, saw) = (Rc::clone(&asked), Rc::clone(&seen));
    vcx.update(|_, cx| {
        cx.subscribe(&list, move |_, ev: &MessageListEvent, _| {
            if let MessageListEvent::Seen(id) = ev {
                saw.set(id.get());
            }
            let mut asked = sink.borrow_mut();
            let page = matches!(
                ev,
                MessageListEvent::NeedOlder | MessageListEvent::NeedNewer
            );
            if page && !asked.contains(ev) {
                asked.push(*ev);
            }
        })
        .detach();
    });
    let held = all.len().saturating_sub(PAGE)..all.len();
    let mut open = Open {
        window,
        list,
        all,
        held: held.clone(),
        asked,
        seen,
        built,
        vcx,
    };
    open.change(|win| {
        win.set_blocked(&[UserId::new(SPAM).unwrap()]);
    });
    let rows = open.all[held].to_vec().into();
    let snapshot = DeltaKind::WindowSnapshot {
        window: w(),
        rev: Rev(1),
        rows,
        stale: false,
    };
    let edges = open.edges();
    open.apply(vec![snapshot, edges]);
    open
}

impl Open {
    fn change(&mut self, change: impl FnOnce(&mut MessageWindow)) {
        self.vcx.update(|_, cx| {
            self.window.update(cx, |win, cx| {
                change(win);
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn apply(&mut self, kinds: Vec<DeltaKind>) {
        self.change(|win| {
            for kind in kinds {
                win.apply(&Delta {
                    session_id: SessionId::new(3).unwrap(),
                    rev: Rev(1),
                    kind,
                });
            }
        });
    }

    fn edges(&self) -> DeltaKind {
        let edge = |end| match end {
            true => HistoryEdge::End,
            false => HistoryEdge::More,
        };
        DeltaKind::HistoryChanged {
            window: w(),
            older: edge(self.held.start == 0),
            newer: edge(self.held.end == self.all.len()),
        }
    }

    fn keys(&self, rows: Range<usize>) -> Vec<MessageKey> {
        self.all[rows].iter().map(|r| r.key).collect()
    }

    /// Answers what the list asked for, one page after another, as the client
    /// does: a page past what a window holds pushes out the other end.
    /// Returns how many pages that took, at most `most`.
    fn answer(&mut self, most: usize) -> usize {
        for n in 0..most {
            let Some(ask) = self.asked.borrow_mut().pop() else {
                return n;
            };
            let held = self.held.clone();
            let mut kinds = Vec::new();
            let lost = if ask == MessageListEvent::NeedOlder {
                self.held.start = held.start.saturating_sub(PAGE);
                kinds.push(DeltaKind::MessagesPrepended {
                    window: w(),
                    rows: self.all[self.held.start..held.start].to_vec(),
                });
                self.held.end = held.end.min(self.held.start + HISTORY_ROWS);
                self.held.end..held.end
            } else {
                self.held.end = (held.end + PAGE).min(self.all.len());
                kinds.push(DeltaKind::MessagesAppended {
                    window: w(),
                    rows: self.all[held.end..self.held.end].to_vec(),
                });
                self.held.start = held.start.max(self.held.end.saturating_sub(HISTORY_ROWS));
                held.start..self.held.start
            };
            if !lost.is_empty() {
                kinds.push(DeltaKind::MessagesUnloaded {
                    window: w(),
                    keys: self.keys(lost),
                });
            }
            kinds.push(self.edges());
            self.apply(kinds);
        }
        most
    }

    fn wheel(&mut self, dy: f32) {
        self.vcx.simulate_event(ScrollEvent {
            position: point(px(200.), px(150.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.vcx.run_until_parked();
    }

    fn shows(&mut self, name: String) -> bool {
        self.vcx.debug_bounds(name.leak()).is_some()
    }

    fn top(&mut self, name: &'static str) -> Option<Pixels> {
        self.vcx.debug_bounds(name).map(|b| b.top())
    }
}

/// The run is one line, whatever it holds: a draw builds that and no more.
#[gpui::test]
fn folded_messages_are_not_built(cx: &mut TestAppContext) {
    let mut o = open(cx, 2_000, 0..2_000);
    while o.held.start > 0 {
        o.wheel(100.);
        assert_eq!(o.answer(3), 1);
    }
    assert!(o.shows("run-1".into()));
    o.built.set(0);
    o.change(|_| {});
    assert_eq!(o.built.get(), 1);

    // Shown, they are rows like any other.
    let head = o.all[0].key;
    o.change(|win| assert!(win.toggle_run(head)));
    assert!(o.shows("row-2000".into()), "still at the newest");
    o.built.set(0);
    o.change(|_| {});
    assert!((10..200).contains(&o.built.get()), "{}", o.built.get());
}

/// More folded messages than a window holds: a page at one end pushes out
/// the other, and still each step of the wheel is one page its way.
#[gpui::test]
fn the_wheel_gets_past_more_folded_messages_than_are_held(cx: &mut TestAppContext) {
    let mut o = open(cx, 3_000, 300..3_000);
    assert_eq!(o.answer(9), 0, "none before the reader asks");
    let mut steps = 0;
    while !o.shows("row-280".into()) {
        o.wheel(100.);
        assert!(o.answer(9) <= 1, "held {:?}", o.held);
        steps += 1;
        assert!(steps < 60, "held {:?}", o.held);
    }
    assert_eq!(o.held.len(), HISTORY_ROWS, "the window is full");

    steps = 0;
    while o.held.end < o.all.len() {
        o.wheel(-100.);
        assert!(o.answer(9) <= 1, "held {:?}", o.held);
        steps += 1;
        assert!(steps < 60, "held {:?}", o.held);
    }
    let run = format!("run-{}", o.held.start + 1);
    assert!(o.shows(run), "only the run is left");
}

/// A conversation without folded messages asks as before, also when full.
#[gpui::test]
fn a_full_window_without_folds_asks_ahead(cx: &mut TestAppContext) {
    let mut o = open(cx, 2_600, 0..0);
    for _ in 0..400 {
        o.wheel(150.);
        o.answer(1);
    }
    assert_eq!(o.held, 0..HISTORY_ROWS);
    for _ in 0..400 {
        o.wheel(-150.);
        assert!(o.answer(9) <= 1, "held {:?}", o.held);
    }
    assert_eq!(o.held.end, o.all.len());
}

/// A line of folded messages in view counts all of them as seen.
#[gpui::test]
fn the_line_of_a_run_is_as_seen_as_its_newest_message(cx: &mut TestAppContext) {
    let mut o = open(cx, 100, 90..100);
    o.wheel(10.);
    assert!(o.shows("run-91".into()));
    assert_eq!(o.seen.get(), 100);
}

/// The line at the top stays there when an older page makes its run longer,
/// and takes the place of a message at the top that is folded.
#[gpui::test]
fn the_line_of_a_run_stays_at_the_top(cx: &mut TestAppContext) {
    let mut o = open(cx, 300, 50..230);
    // The run's line, half out of view.
    while !o.shows("run-201".into()) {
        o.wheel(100.);
    }
    o.wheel(300.);
    o.wheel(-12.);
    assert_eq!(o.held, 200..300);
    assert_eq!(o.top("run-201"), Some(px(-12.)));
    assert_eq!(o.answer(1), 1);
    assert_eq!(o.top("run-101"), Some(px(-12.)));

    // Shown, read from the middle, and folded again.
    let head = o.all[100].key;
    o.change(|win| assert!(win.toggle_run(head)));
    o.wheel(-1_000.);
    assert!(o.shows("row-160".into()) && !o.shows("row-101".into()));
    o.change(|win| assert!(win.toggle_run(head)));
    assert_eq!(o.top("run-101"), Some(px(0.)));
}

/// A reader who left at a message that is folded since comes back to its line.
#[gpui::test]
fn a_folded_message_is_found_at_its_line(cx: &mut TestAppContext) {
    let mut o = open(cx, 100, 40..60);
    let place = Anchor {
        key: o.all[50].key,
        offset: px(7.),
    };
    let list = o.list.clone();
    let back = |l: &mut MessageList, cx: &mut Context<MessageList>| l.return_to(place, cx);
    assert!(o.vcx.update(|_, cx| list.update(cx, back)));
    o.vcx.run_until_parked();
    assert_eq!(o.top("run-41"), Some(px(0.)));
}
