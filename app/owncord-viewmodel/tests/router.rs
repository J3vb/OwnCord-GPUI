//! The view-model router under GPUI: narrow notifies, barrier handling and
//! the event pump end to end.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};
use owncord_bridge::Wake;
use owncord_client::types::{
    Byline, ChannelId, ChannelKind, ChannelRow, DeltaGroup, DeltaKind, DeltaSink as _, MessageId,
    MessageKey, MessageRow, Rev, RowState, SessionId, SharedAccumulator, UserId, WindowKey,
};
use owncord_viewmodel::{Route, TimeZone, ViewModels, start_pump};

fn sid(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

fn channel(id: i64, name: &str) -> Arc<ChannelRow> {
    Arc::new(ChannelRow {
        id: ch(id),
        name: Arc::from(name),
        kind: ChannelKind::Text,
        category_id: None,
        category: None,
        category_position: 0,
        position: id,
        topic: None,
        can_send: None,
        nsfw: false,
        private: false,
    })
}

fn msg(id: i64, chan: i64) -> Arc<MessageRow> {
    Arc::new(MessageRow {
        key: MessageKey::Server(MessageId::new(id).unwrap()),
        channel: ch(chan),
        author: UserId::new(7).unwrap(),
        author_name: Arc::from("me"),
        byline: Byline::Member,
        kind: None,
        content: Arc::from("hello"),
        rich: owncord_client::types::rich_of("hello"),
        timestamp: Arc::from("2026-12-16T18:00:00Z"),
        edited_at: None,
        attachments: 0,
        client_message_id: None,
        mentions: Default::default(),
        state: RowState::Delivered,
    })
}

fn tree(s: SessionId) -> DeltaGroup {
    DeltaGroup::new(
        s,
        Rev(1),
        vec![DeltaKind::ChannelTreeChanged {
            channels: Arc::from(vec![channel(1, "general"), channel(2, "random")]),
        }],
    )
}

#[gpui::test]
fn only_changed_entities_are_notified(cx: &mut TestAppContext) {
    let acked = Rc::new(RefCell::new(Vec::new()));
    let a = Rc::clone(&acked);
    let models = cx.update(|cx| {
        cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(move |s| a.borrow_mut().push(s))))
    });
    let tree_notes = Rc::new(Cell::new(0));
    let win_notes = Rc::new(Cell::new(0));
    let (t, w) = (Rc::clone(&tree_notes), Rc::clone(&win_notes));
    let _subs = cx.update(|cx| {
        let (tree, win) =
            models.update(cx, |m, cx| (m.tree.clone(), m.window(WindowKey(ch(1)), cx)));
        (
            cx.observe(&tree, move |_, _| t.set(t.get() + 1)),
            cx.observe(&win, move |_, _| w.set(w.get() + 1)),
        )
    });

    cx.update(|cx| models.update(cx, |m, cx| m.apply_group(tree(sid(1)), cx)));
    cx.run_until_parked();
    assert_eq!((tree_notes.get(), win_notes.get()), (1, 0));

    // Three appends in one group: the window is notified once, the tree not.
    let group = DeltaGroup::new(
        sid(1),
        Rev(2),
        (1..=3)
            .map(|i| DeltaKind::MessagesAppended {
                window: WindowKey(ch(1)),
                rows: vec![msg(i, 1)],
            })
            .collect(),
    );
    let applied = cx.update(|cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    cx.run_until_parked();
    assert_eq!(applied.windows, 1);
    assert_eq!((tree_notes.get(), win_notes.get()), (1, 1));

    // The barrier clears the session, acknowledges it once, and later
    // groups of that session are dropped.
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.navigator.update(cx, |n, _| n.open_channel(sid(1), ch(1)));
            m.apply_group(
                DeltaGroup::new(sid(1), Rev(3), vec![DeltaKind::SessionEnded]),
                cx,
            )
        })
    });
    assert_eq!(*acked.borrow(), vec![sid(1)]);
    let late = cx.update(|cx| models.update(cx, |m, cx| m.apply_group(tree(sid(1)), cx)));
    assert!(late.dropped);
    cx.update(|cx| {
        let m = models.read(cx);
        assert!(m.tree.read(cx).groups().is_empty());
        assert_eq!(m.navigator.read(cx).main(), Route::Connect);
    });
}

#[gpui::test]
fn the_pump_applies_pushed_groups(cx: &mut TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let acc = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let _pump = cx.update(|cx| start_pump(&models, Arc::clone(&acc), wake, |_| {}, cx));
    acc.push(tree(sid(2)));
    acc.push(DeltaGroup::new(
        sid(2),
        Rev(2),
        vec![DeltaKind::MessagesAppended {
            window: WindowKey(ch(2)),
            rows: vec![msg(1, 2), msg(2, 2)],
        }],
    ));
    cx.run_until_parked();
    cx.update(|cx| {
        let win = models.update(cx, |m, cx| m.window(WindowKey(ch(2)), cx));
        assert_eq!(win.read(cx).len(), 2);
        assert_eq!(models.read(cx).tree.read(cx).text_channels().len(), 2);
    });
}

/// Removing the open channel moves the main pane to the server view; a
/// removed channel that is not open leaves the route alone.
#[gpui::test]
fn a_removed_open_channel_is_left(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let removed = |c: i64| {
        DeltaGroup::new(
            sid(1),
            Rev(2),
            vec![DeltaKind::ChannelRemoved { channel: ch(c) }],
        )
    };
    cx.update(|cx| {
        models.update(cx, |m, cx| {
            m.apply_group(tree(sid(1)), cx);
            m.navigator.update(cx, |n, _| n.open_channel(sid(1), ch(2)));
            m.apply_group(removed(1), cx);
        });
        let route = models.read(cx).navigator.read(cx).main();
        assert_eq!(
            route,
            Route::Channel {
                session: sid(1),
                channel: ch(2)
            }
        );
        models.update(cx, |m, cx| m.apply_group(removed(2), cx));
        let route = models.read(cx).navigator.read(cx).main();
        assert_eq!(route, Route::Server { session: sid(1) });
    });
}

/// `after_turn` runs once per turn, after the turn's groups were applied,
/// and `open_window` never creates a window.
#[gpui::test]
fn after_turn_sees_the_applied_groups(cx: &mut TestAppContext) {
    let wake = Arc::new(Wake::new());
    let w = Arc::clone(&wake);
    let acc = Arc::new(SharedAccumulator::new(move || w.wake()));
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let seen: Rc<RefCell<Vec<usize>>> = Rc::default();
    let log = Rc::clone(&seen);
    let watched = models.clone();
    let _pump = cx.update(|cx| {
        start_pump(
            &models,
            Arc::clone(&acc),
            wake,
            move |cx| {
                log.borrow_mut()
                    .push(watched.read(cx).tree.read(cx).text_channels().len())
            },
            cx,
        )
    });
    cx.update(|cx| assert!(models.read(cx).open_window(WindowKey(ch(2))).is_none()));
    acc.push(tree(sid(2)));
    cx.run_until_parked();
    assert_eq!(*seen.borrow(), vec![2]);
    cx.update(|cx| assert!(models.read(cx).open_window(WindowKey(ch(2))).is_none()));
}
