//! MessageList anchoring and paging asks: the reader's row stays where it
//! is on screen across a prepend, an in-place change of that row and a
//! revalidation snapshot; nearing an end asks for a page.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement, ListOffset,
    Modifiers, MouseButton, ParentElement as _, Pixels, Render, ScrollDelta, ScrollEvent,
    Styled as _, TestAppContext, VisualTestContext, Window, div, point, px, size,
};
use owncord_client::types::{
    ChannelId, Delta, DeltaKind, HistoryEdge, JumpLanding, MessageKey, MessageRow, Rev, SessionId,
    WindowKey,
};
use owncord_ui::message_row::RowLook;
use owncord_ui::theme::{Adjust, Density};
use owncord_ui::{Anchor, MessageList, MessageListEvent, Page, RenderRow, Theme, ThemeTokens};
use owncord_viewmodel::{MessageWindow, TimeZone, fixtures};

const CH: i64 = 1;

fn w() -> WindowKey {
    WindowKey(ChannelId::new(CH).unwrap())
}

fn delta(rev: u64, kind: DeltaKind) -> Delta {
    Delta {
        session_id: SessionId::new(3).unwrap(),
        rev: Rev(rev),
        kind,
    }
}

fn id_of(key: MessageKey) -> i64 {
    match key {
        MessageKey::Server(id) => id.get(),
        MessageKey::Local(_) => panic!("a local row"),
    }
}

thread_local! {
    /// Added to every row's height: a rename that rewraps the rows.
    static GROWTH: std::cell::Cell<f32> = const { std::cell::Cell::new(0.) };
    /// The look the list settles on; the Log looks add to a row's height.
    static LOOK: Rc<std::cell::Cell<RowLook>> = Rc::default();
}

/// Rows of different heights, so a wrong anchor shows as a moved row.
fn render_row() -> RenderRow {
    Rc::new(|r, _, _, _| {
        let id = id_of(r.row.key);
        let extra = f32::from(u8::try_from(id % 4).unwrap()) * 7. + GROWTH.get();
        let extra = extra
            + match LOOK.with(|l| l.get()) {
                RowLook::Log => 13.,
                RowLook::LogTight => 5.,
                _ => 0.,
            };
        div()
            .debug_selector(move || format!("row-{id}"))
            .h(px(20. + extra))
            .child(r.row.content.to_string())
            .into_any_element()
    })
}

struct Host(Entity<MessageList>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.0.clone())
    }
}

struct Open {
    list: Entity<MessageList>,
    window: Entity<MessageWindow>,
    vcx: VisualTestContext,
    events: Rc<RefCell<Vec<MessageListEvent>>>,
    rows: Arc<[Arc<MessageRow>]>,
}

/// A 400 x 300 window on rows 101..=300 of 300, older history left.
fn open(cx: &mut TestAppContext) -> Open {
    owncord_ui::testing::init(cx);
    let rows = fixtures::messages(CH, 300);
    let window = cx.new(|_| MessageWindow::new(w(), TimeZone::UTC));
    window.update(cx, |win, _| {
        win.apply(&delta(
            1,
            DeltaKind::WindowSnapshot {
                window: w(),
                rev: Rev(1),
                rows: rows[100..].to_vec().into(),
                stale: false,
            },
        ));
        win.apply(&delta(
            1,
            DeltaKind::HistoryChanged {
                window: w(),
                older: HistoryEdge::More,
                newer: HistoryEdge::End,
            },
        ));
    });
    let source = window.clone();
    let mut list = None;
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), |_, cx| {
            let l = cx.new(|cx| MessageList::new(source, render_row(), cx));
            list = Some(l.clone());
            cx.new(|_| Host(l))
        });
    let list = list.unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&events);
    vcx.update(|_, cx| {
        cx.subscribe(&list, move |_, ev: &MessageListEvent, _| {
            sink.borrow_mut().push(*ev);
        })
        .detach();
    });
    vcx.run_until_parked();
    Open {
        list,
        window,
        vcx,
        events,
        rows,
    }
}

impl Open {
    fn apply(&mut self, rev: u64, kind: DeltaKind) {
        self.vcx.update(|_, cx| {
            self.window.update(cx, |win, cx| {
                win.apply(&delta(rev, kind));
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    /// Scrolls so `item_ix` starts `offset` above the top.
    fn scroll_to(&mut self, item_ix: usize, offset: f32) {
        self.vcx.update(|_, cx| {
            self.list.update(cx, |l, cx| {
                l.list_state().scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(offset),
                });
                cx.notify();
            });
        });
        self.vcx.run_until_parked();
    }

    fn wheel(&mut self, dy: f32) {
        self.vcx.simulate_event(ScrollEvent {
            position: point(px(200.), px(150.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
        self.vcx.run_until_parked();
    }

    fn anchor(&mut self) -> Anchor {
        self.vcx
            .read_entity(&self.list, |l, _| l.anchor())
            .expect("not following the tail")
    }

    fn bounds(&mut self, key: MessageKey) -> Bounds<Pixels> {
        let name = format!("row-{}", id_of(key));
        self.vcx
            .debug_bounds(Box::leak(name.clone().into_boxed_str()))
            .unwrap_or_else(|| panic!("{name} was not drawn"))
    }
}

#[gpui::test]
fn a_place_no_longer_held_returns_to_the_nearest_newer_row(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.scroll_to(60, 9.);
    let place = o.anchor();
    let gone = o.rows[100..250].iter().map(|r| r.key).collect();
    o.apply(
        2,
        DeltaKind::MessagesUnloaded {
            window: w(),
            keys: gone,
        },
    );
    o.scroll_to(49, 0.);
    let back = o
        .vcx
        .update(|_, cx| o.list.update(cx, |l, cx| l.return_to(place, cx)));
    o.vcx.run_until_parked();
    assert!(back);
    assert_eq!(o.anchor().key, o.rows[250].key);
}

#[gpui::test]
fn a_prepend_keeps_the_reader_in_place(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.scroll_to(60, 9.);
    let anchor = o.anchor();
    let y = o.bounds(anchor.key).origin.y;
    let older = o.rows[..100].to_vec();
    o.apply(
        2,
        DeltaKind::MessagesPrepended {
            window: w(),
            rows: older,
        },
    );
    assert_eq!(o.anchor(), anchor);
    assert_eq!(o.bounds(anchor.key).origin.y, y);
}

#[gpui::test]
fn an_in_place_change_of_the_top_row_keeps_the_reader_in_place(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.scroll_to(60, 9.);
    let anchor = o.anchor();
    let y = o.bounds(anchor.key).origin.y;
    let top = id_of(anchor.key);
    let mut row = (*o.rows[usize::try_from(top - 1).unwrap()]).clone();
    row.content = Arc::from("edited");
    o.apply(
        2,
        DeltaKind::MessageReplaced {
            window: w(),
            row: Arc::new(row),
        },
    );
    assert_eq!(o.anchor(), anchor);
    assert_eq!(o.bounds(anchor.key).origin.y, y);
}

/// A name that every row shows changes (a mention resolves wider): every
/// row is measured again and the reader's row stays where it was.
#[gpui::test]
fn remeasuring_every_row_keeps_the_reader_in_place(cx: &mut TestAppContext) {
    GROWTH.set(0.);
    let mut o = open(cx);
    o.scroll_to(60, 9.);
    let anchor = o.anchor();
    let y = o.bounds(anchor.key).origin.y;
    let below = o.rows[usize::try_from(id_of(anchor.key)).unwrap()].key;
    let gap = o.bounds(below).origin.y - y;
    GROWTH.set(11.);
    o.vcx
        .update(|_, cx| o.list.update(cx, MessageList::remeasure_all));
    o.vcx.run_until_parked();
    assert_eq!(o.anchor(), anchor);
    assert_eq!(o.bounds(anchor.key).origin.y, y);
    // The rows did grow: the next row moved down by the growth.
    assert_eq!(o.bounds(below).origin.y - y, gap + px(11.));
    GROWTH.set(0.);
}

/// Another density, or a width that has room for another look, measures every
/// row again and the reader's row stays where it was; the new look shows in
/// the first frame at the new width.
#[gpui::test]
fn another_density_or_width_keeps_the_reader_in_place(cx: &mut TestAppContext) {
    let mut o = open(cx);
    let look = LOOK.with(Rc::clone);
    o.vcx.update(|_, cx| {
        let look = Rc::clone(&look);
        o.list.update(cx, |l, cx| l.follow_density(look, true, cx));
    });
    o.scroll_to(60, 9.);
    let anchor = o.anchor();
    let y = o.bounds(anchor.key).origin.y;
    let below = o.rows[usize::try_from(id_of(anchor.key)).unwrap()].key;
    let gap = o.bounds(below).origin.y - y;
    o.vcx.update(|w, cx| {
        let log = ThemeTokens::gunmetal().adjusted(Adjust {
            density: Density::Log,
            ..Adjust::default()
        });
        Theme::install(log, cx);
        w.refresh();
    });
    o.vcx.run_until_parked();
    for (width, expected, more) in [
        (400., RowLook::LogTight, 5.),
        (600., RowLook::Log, 13.),
        (300., RowLook::Cosy, 0.),
    ] {
        o.vcx.simulate_resize(size(px(width), px(300.)));
        o.vcx.run_until_parked();
        assert_eq!(look.get(), expected, "{width}");
        assert_eq!(o.anchor(), anchor, "{width}");
        assert_eq!(o.bounds(anchor.key).origin.y, y, "{width}");
        let now = o.bounds(below).origin.y - y;
        assert_eq!(now, gap + px(more), "{width}");
    }
}

/// A revalidation snapshot resets the list; the reader comes back to the
/// same row at the same place, or to the next newer row when it is gone.
#[gpui::test]
fn a_snapshot_brings_the_reader_back(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.scroll_to(60, 9.);
    let anchor = o.anchor();
    let y = o.bounds(anchor.key).origin.y;
    let snapshot = |rows: Vec<Arc<MessageRow>>, rev| DeltaKind::WindowSnapshot {
        window: w(),
        rev: Rev(rev),
        rows: rows.into(),
        stale: false,
    };
    // One newer row arrived meanwhile.
    let mut rows = o.rows[100..].to_vec();
    rows.push(fixtures::messages(CH, 301)[300].clone());
    o.apply(2, snapshot(rows.clone(), 2));
    assert_eq!(o.anchor(), anchor);
    assert_eq!(o.bounds(anchor.key).origin.y, y);

    // The anchored row was deleted.
    rows.retain(|r| r.key != anchor.key);
    o.apply(3, snapshot(rows, 3));
    let next = o.anchor();
    assert_eq!(id_of(next.key), id_of(anchor.key) + 1);
    assert_eq!(next.offset, px(0.));
}

/// Nearing the oldest row asks for older history; the live edge reports
/// itself and asks to release history.
#[gpui::test]
fn the_ends_ask_for_pages_and_report_the_live_edge(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.wheel(400.);
    assert!(
        o.events
            .borrow()
            .contains(&MessageListEvent::AtBottom(false)),
        "{:?}",
        o.events.borrow()
    );
    assert!(!o.events.borrow().contains(&MessageListEvent::NeedOlder));
    o.scroll_to(10, 0.);
    o.wheel(10.);
    assert!(o.events.borrow().contains(&MessageListEvent::NeedOlder));
    o.events.borrow_mut().clear();
    o.vcx
        .update(|_, cx| o.list.update(cx, |l, cx| l.scroll_to_end(cx)));
    o.vcx.run_until_parked();
    o.wheel(-1.);
    let ev = o.events.borrow().clone();
    assert!(ev.contains(&MessageListEvent::AtBottom(true)), "{ev:?}");
    assert!(ev.contains(&MessageListEvent::AtLiveEdge), "{ev:?}");
}

#[gpui::test]
fn an_empty_window_shows_placeholders_then_the_start_then_rows(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let window = cx.new(|_| MessageWindow::new(w(), TimeZone::UTC));
    let source = window.clone();
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), |_, cx| {
            let l = cx.new(|cx| {
                let mut l = MessageList::new(source, render_row(), cx);
                l.set_start_view(
                    Rc::new(|_, _| {
                        div()
                            .debug_selector(|| "start".into())
                            .h(px(40.))
                            .into_any_element()
                    }),
                    cx,
                );
                l
            });
            cx.new(|_| Host(l))
        });
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("message-skeleton").is_some(), "loading");
    assert!(vcx.debug_bounds("start").is_none());

    let apply = |vcx: &mut VisualTestContext, kind| {
        vcx.update(|_, cx| {
            window.update(cx, |win, cx| {
                win.apply(&delta(1, kind));
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    apply(
        &mut vcx,
        DeltaKind::WindowSnapshot {
            window: w(),
            rev: Rev(1),
            rows: Arc::from(Vec::new()),
            stale: false,
        },
    );
    assert!(
        vcx.debug_bounds("message-skeleton").is_some(),
        "still loading until the history's start is known"
    );
    apply(
        &mut vcx,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::End,
        },
    );
    assert!(vcx.debug_bounds("message-skeleton").is_none());
    assert!(vcx.debug_bounds("start").is_some(), "an empty channel");

    let first = fixtures::messages(CH, 1);
    apply(
        &mut vcx,
        DeltaKind::MessagesAppended {
            window: w(),
            rows: first.to_vec(),
        },
    );
    assert!(vcx.debug_bounds("start").is_none());
    assert!(
        vcx.debug_bounds("row-1").is_some(),
        "the first message replaces the start view"
    );
}

/// Scrolled up, the list says that the end is far and which newest message
/// came into view; back near the end it says so without a scroll event of
/// its own.
#[gpui::test]
fn the_list_reports_what_came_into_view(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.scroll_to(20, 0.);
    let seen = |o: &Open| {
        o.events.borrow().iter().rev().find_map(|e| match e {
            MessageListEvent::Seen(id) => Some(*id),
            _ => None,
        })
    };
    assert!(o.events.borrow().contains(&MessageListEvent::Away(true)));
    let first = seen(&o).expect("rows in view");
    o.scroll_to(30, 0.);
    let next = seen(&o).unwrap();
    assert!(next > first);
    o.scroll_to(20, 0.);
    assert_eq!(seen(&o), Some(next), "only newer ones are reported");

    // Everything after the last row fits: the end is followed again.
    let last = o.rows.last().unwrap().key;
    let list = o.list.clone();
    o.vcx
        .update(|_, cx| list.update(cx, |l, cx| l.open_at(last, cx)));
    o.vcx.run_until_parked();
    let events = o.events.borrow();
    assert_eq!(
        events
            .iter()
            .rev()
            .find(|e| matches!(e, MessageListEvent::AtBottom(_))),
        Some(&MessageListEvent::AtBottom(true))
    );
    assert!(events.contains(&MessageListEvent::Away(false)));
}

/// A jump answered with a snapshot around the message scrolls to it, with a
/// few rows above for context, off the live tail; a jump to a message the
/// window does not hold is reported as not found and leaves the reader.
#[gpui::test]
fn a_jump_scrolls_to_the_message(cx: &mut TestAppContext) {
    let mut o = open(cx);
    let target = o.rows[20].key;
    o.apply(
        2,
        DeltaKind::WindowSnapshot {
            window: w(),
            rev: Rev(2),
            rows: o.rows[0..100].to_vec().into(),
            stale: false,
        },
    );
    o.apply(
        2,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::More,
        },
    );
    let MessageKey::Server(message) = target else {
        panic!("a server row");
    };
    o.apply(
        2,
        DeltaKind::JumpTarget {
            window: w(),
            message,
            landing: JumpLanding::Found,
        },
    );
    let top = o.anchor();
    assert_eq!(
        id_of(top.key),
        id_of(o.rows[20 - owncord_ui::message_list::JUMP_CONTEXT_ROWS].key)
    );
    let _ = o.bounds(target);
    assert!(o.events.borrow().contains(&MessageListEvent::Jumped {
        message,
        landing: JumpLanding::Found
    }));
    assert_eq!(
        o.vcx.read_entity(&o.window, |w, _| w.highlight()),
        Some(message)
    );

    let gone = owncord_client::types::MessageId::new(9_999).unwrap();
    o.apply(
        3,
        DeltaKind::JumpTarget {
            window: w(),
            message: gone,
            landing: JumpLanding::Found,
        },
    );
    assert_eq!(id_of(o.anchor().key), id_of(top.key), "the reader stays");
    assert!(o.events.borrow().contains(&MessageListEvent::Jumped {
        message: gone,
        landing: JumpLanding::Gone
    }));
}

/// A read that failed says so over the rows, with a Retry that asks for the
/// same end; the first read says it in the middle.
#[gpui::test]
fn failed_reads_say_so_and_retry_asks_again(cx: &mut TestAppContext) {
    let mut o = open(cx);
    let ends = |o: &mut Open, older, newer| {
        o.window.update(&mut o.vcx, |win, cx| {
            win.apply(&delta(
                2,
                DeltaKind::HistoryChanged {
                    window: w(),
                    older,
                    newer,
                },
            ));
            cx.notify();
        });
        o.vcx.run_until_parked();
    };
    let retry = |o: &mut Open| {
        o.events.borrow_mut().clear();
        let at = o.vcx.debug_bounds("messages-retry").unwrap().center();
        o.vcx.simulate_click(at, gpui::Modifiers::default());
        o.events.borrow().clone()
    };
    // Far from the oldest row nothing is said.
    ends(&mut o, HistoryEdge::Failed, HistoryEdge::End);
    assert!(o.vcx.debug_bounds("messages-older-failed").is_none());
    o.scroll_to(0, 0.);
    let first = o.vcx.debug_bounds("row-101").unwrap();
    assert!(o.vcx.debug_bounds("messages-older-failed").is_some());
    assert!(retry(&mut o).contains(&MessageListEvent::NeedOlder));

    ends(&mut o, HistoryEdge::Loading, HistoryEdge::End);
    assert!(o.vcx.debug_bounds("messages-older-failed").is_none());
    assert!(o.vcx.debug_bounds("messages-older-loading").is_some());
    assert_eq!(
        o.vcx.debug_bounds("row-101").unwrap(),
        first,
        "no row moved"
    );

    o.scroll_to(195, 0.);
    ends(&mut o, HistoryEdge::More, HistoryEdge::Failed);
    assert!(o.vcx.debug_bounds("messages-newer-failed").is_some());
    assert!(retry(&mut o).contains(&MessageListEvent::NeedNewer));

    // Few rows, all in view while the list follows its end.
    o.window.update(&mut o.vcx, |win, cx| {
        win.apply(&delta(
            3,
            DeltaKind::WindowSnapshot {
                window: w(),
                rev: Rev(3),
                rows: fixtures::messages(CH, 5),
                stale: false,
            },
        ));
        cx.notify();
    });
    ends(&mut o, HistoryEdge::Loading, HistoryEdge::End);
    assert!(o.vcx.debug_bounds("messages-older-loading").is_some());

    // No rows at all: the first read failed.
    o.window.update(&mut o.vcx, |win, cx| {
        win.apply(&delta(
            4,
            DeltaKind::WindowSnapshot {
                window: w(),
                rev: Rev(4),
                rows: Arc::from(Vec::new()),
                stale: false,
            },
        ));
        cx.notify();
    });
    ends(&mut o, HistoryEdge::Failed, HistoryEdge::End);
    assert!(o.vcx.debug_bounds("message-skeleton").is_none());
    assert_eq!(retry(&mut o), [MessageListEvent::NeedOlder]);
}

/// Page Up and Page Down leave an eighth of what was read in view, and the
/// way back ends at the live edge.
#[gpui::test]
fn a_page_keeps_the_last_lines_in_view(cx: &mut TestAppContext) {
    let mut o = open(cx);
    let page = |o: &mut Open, towards| {
        o.vcx
            .update(|_, cx| o.list.update(cx, |l, cx| l.scroll_page(towards, cx)));
        o.vcx.run_until_parked();
    };
    page(&mut o, Page::Older);
    let above_end = o.vcx.read_entity(&o.list, |l, _| {
        let s = l.list_state();
        s.max_offset_for_scrollbar().y + s.scroll_px_offset_for_scrollbar().y
    });
    assert_eq!(above_end, px(300. * 0.875));

    let at = o.anchor();
    page(&mut o, Page::Older);
    assert_ne!(o.anchor(), at);
    page(&mut o, Page::Newer);
    assert_eq!(o.anchor().key, at.key);
    page(&mut o, Page::Newer);
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));

    // From the top there is nothing further up.
    o.scroll_to(0, 0.);
    let top = o.anchor();
    page(&mut o, Page::Older);
    assert_eq!(o.anchor(), top);
}

/// Deep in history, reaching the end of the held rows leaves the reader
/// there when the next page arrives, and does not ask for one after another.
#[gpui::test]
fn a_newer_page_arrives_below_the_reader(cx: &mut TestAppContext) {
    let mut o = open(cx);
    o.apply(
        2,
        DeltaKind::WindowSnapshot {
            window: w(),
            rev: Rev(2),
            rows: o.rows[0..100].to_vec().into(),
            stale: false,
        },
    );
    o.apply(
        2,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::More,
        },
    );
    for _ in 0..20 {
        o.wheel(1_000.);
    }
    for _ in 0..20 {
        o.wheel(-1_000.);
    }
    let last = o.rows[99].key;
    let y = o.bounds(last).origin.y;
    o.apply(
        3,
        DeltaKind::MessagesAppended {
            window: w(),
            rows: o.rows[100..200].to_vec(),
        },
    );
    assert!(
        (o.bounds(last).origin.y - y).abs() <= px(3.),
        "the reader stays"
    );
    assert!(!o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));

    // The last page reaches the present; scrolling down follows again.
    o.apply(
        4,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::End,
        },
    );
    assert!(!o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
    for _ in 0..20 {
        o.wheel(-1_000.);
    }
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
}

/// Detached on rows 101..=200, deep in history.
fn detached(o: &mut Open) {
    o.apply(
        2,
        DeltaKind::WindowSnapshot {
            window: w(),
            rev: Rev(2),
            rows: o.rows[0..100].to_vec().into(),
            stale: false,
        },
    );
    o.apply(
        2,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::More,
        },
    );
}

#[gpui::test]
fn asking_for_the_newest_follows_a_last_page_that_was_on_its_way(cx: &mut TestAppContext) {
    let mut o = open(cx);
    detached(&mut o);
    o.vcx.update(|_, cx| {
        o.list.update(cx, MessageList::scroll_to_end);
    });
    o.vcx.run_until_parked();
    o.apply(
        3,
        DeltaKind::MessagesAppended {
            window: w(),
            rows: o.rows[100..].to_vec(),
        },
    );
    o.apply(
        4,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::End,
            newer: HistoryEdge::End,
        },
    );
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
}

#[gpui::test]
fn asking_for_the_newest_from_deep_history_lands_at_the_end(cx: &mut TestAppContext) {
    let mut o = open(cx);
    detached(&mut o);
    o.vcx.update(|_, cx| {
        o.list.update(cx, MessageList::scroll_to_end);
    });
    o.vcx.run_until_parked();
    // The sent message shows before the newest page is read.
    o.apply(
        3,
        DeltaKind::MessagesAppended {
            window: w(),
            rows: o.rows[299..].to_vec(),
        },
    );
    o.apply(
        4,
        DeltaKind::WindowSnapshot {
            window: w(),
            rev: Rev(4),
            rows: o.rows[200..].to_vec().into(),
            stale: false,
        },
    );
    o.apply(
        4,
        DeltaKind::HistoryChanged {
            window: w(),
            older: HistoryEdge::More,
            newer: HistoryEdge::End,
        },
    );
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
}

#[gpui::test]
fn changes_before_a_redraw_keep_a_reader_deep_in_history(cx: &mut TestAppContext) {
    let mut o = open(cx);
    detached(&mut o);
    for _ in 0..3 {
        o.wheel(200.);
    }
    let before = o.vcx.read_entity(&o.list, |l, _| l.anchor().map(|a| a.key));
    let snapshot = DeltaKind::WindowSnapshot {
        window: w(),
        rev: Rev(5),
        rows: o.rows[0..100].to_vec().into(),
        stale: false,
    };
    let change = DeltaKind::MessageReplaced {
        window: w(),
        row: Arc::clone(&o.rows[10]),
    };
    let window = o.window.clone();
    let apply = move |window: &Entity<MessageWindow>, rev, kind, cx: &mut gpui::App| {
        window.update(cx, |win, cx| {
            win.apply(&delta(rev, kind));
            cx.notify();
        });
    };
    o.vcx.cx.update(|cx| {
        apply(&window, 5, snapshot, cx);
        // After the list saw the first batch, before the next frame.
        cx.defer(move |cx| apply(&window, 6, change, cx));
    });
    o.vcx.run_until_parked();
    let after = o.vcx.read_entity(&o.list, |l, _| l.anchor().map(|a| a.key));
    assert_eq!(after, before);
}

/// The bar takes the reader to older messages and asks for the page before
/// them, and back at its end the list follows the newest message again.
#[gpui::test]
fn the_scroll_bar_reaches_both_ends(cx: &mut TestAppContext) {
    let mut o = open(cx);
    let drag = |o: &mut Open, from: f32, to: f32| {
        let at = |y: f32| point(px(395.), px(y));
        o.vcx.simulate_mouse_move(at(from), None, Modifiers::none());
        o.vcx
            .simulate_mouse_down(at(from), MouseButton::Left, Modifiers::none());
        o.vcx
            .simulate_mouse_move(at(to), MouseButton::Left, Modifiers::none());
        o.vcx
            .simulate_mouse_up(at(to), MouseButton::Left, Modifiers::none());
        o.vcx.run_until_parked();
    };
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
    // Half way is about half way, though no row there was laid out before.
    drag(&mut o, 290., 145.);
    let top = o.anchor().key;
    let ix = o.rows.iter().position(|r| r.key == top).unwrap();
    assert!((160..240).contains(&ix), "{ix}");
    drag(&mut o, 145., 0.);
    assert!(!o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
    assert_eq!(o.anchor().key, o.rows[100].key);
    assert!(o.events.borrow().contains(&MessageListEvent::NeedOlder));
    drag(&mut o, 5., 300.);
    assert!(o.vcx.read_entity(&o.list, |l, _| l.at_bottom()));
}
