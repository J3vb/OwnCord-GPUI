//! Long lists of the window: only the rows in view are built, and the wheel
//! and the keyboard reach all of them.

use owncord_client::types::{
    DeltaGroup, DeltaKind, JumpLanding, MessageId, MessageKey, MessageRow, Rev, VoiceRoom,
};

use super::row_keys::{press, tab_to};
use super::*;

fn shown(vcx: &mut VisualTestContext, name: String) -> bool {
    vcx.debug_bounds(name.leak()).is_some()
}

/// How many of the rows `name-from`, ... are built.
fn built(vcx: &mut VisualTestContext, name: &str, rows: std::ops::Range<i64>) -> usize {
    rows.filter(|n| shown(vcx, format!("{name}-{n}"))).count()
}

fn wheel(vcx: &mut VisualTestContext, over: &'static str, by: f32) {
    let position = bounds(vcx, over).center();
    vcx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(gpui::point(px(0.), px(by))),
        ..ScrollEvent::default()
    });
    vcx.run_until_parked();
}

/// The sample's channels with 300 more text channels above the voice ones.
pub(super) fn many_channels(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64) {
    channels_like(2, 100..400, models, vcx, rev);
}

/// The sample's channels with `more`, which are like channel `like`.
fn channels_like(
    like: i64,
    more: std::ops::Range<i64>,
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
) {
    let mut channels = fixtures::channels().to_vec();
    let like = channels.iter().position(|c| c.id == ch(like)).unwrap();
    let more = more.map(|n| {
        let mut row = (*channels[like]).clone();
        (row.id, row.position) = (ch(n), n);
        row.name = format!("talk-{n}").into();
        Arc::new(row)
    });
    channels.extend(more.collect::<Vec<_>>());
    let channels = channels.into();
    apply(models, vcx, rev, DeltaKind::ChannelTreeChanged { channels });
}

#[gpui::test]
fn a_long_channel_list_builds_the_rows_in_view(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    many_channels(&models, &mut vcx, 50);
    let rows = built(&mut vcx, "channel", 100..400);
    assert!((5..40).contains(&rows), "{rows}");

    // The keys go through the rows that are not there yet.
    tab_to(&shell, &mut vcx, "channels");
    press(&mut vcx, "end");
    assert!(shown(&mut vcx, "channel-11".into()));
    press(&mut vcx, "home down down down down down down enter");
    assert_eq!(open_channel(&shell, &mut vcx), Some(ch(101)));
    assert!(shown(&mut vcx, "category-cat:1".into()));

    // And so does the wheel, which leaves the open channel behind.
    for _ in 0..80 {
        wheel(&mut vcx, "sidebar", -150.);
    }
    assert!(shown(&mut vcx, "channel-11".into()));
    assert!(!shown(&mut vcx, "channel-101".into()));
    let rows = built(&mut vcx, "channel", 100..400);
    assert!((5..40).contains(&rows), "{rows}");
}

/// Rows stand against each other, so that the lines of the tree go on from one
/// to the next.
#[gpui::test]
fn the_rows_of_the_channel_list_leave_no_gap(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let gap = |vcx: &mut VisualTestContext, above, below| {
        bounds(vcx, below).top() - bounds(vcx, above).bottom()
    };
    assert_eq!(gap(&mut vcx, "category-cat:1", "channel-1"), px(0.));
    assert_eq!(gap(&mut vcx, "participant-3", "channel-11"), px(0.));
    many_channels(&models, &mut vcx, 50);
    assert_eq!(gap(&mut vcx, "channel-100", "channel-101"), px(0.));
}

/// The rows make room for the bar only when the list has one.
#[gpui::test]
fn a_channel_list_makes_room_for_its_bar(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = |vcx: &mut VisualTestContext| bounds(vcx, "channel-1").right();
    let short = row(&mut vcx);
    many_channels(&models, &mut vcx, 50);
    vcx.run_until_parked();
    assert_eq!(row(&mut vcx), short - px(9.));
}

/// A channel that gets a line more while it is out of view is that much
/// higher when the wheel brings it back.
#[gpui::test]
fn a_status_set_out_of_view_moves_nothing(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(480.)));
    channels_like(11, 500..540, &models, &mut vcx, 50);
    while shown(&mut vcx, "channel-10".into()) || !shown(&mut vcx, "channel-500".into()) {
        wheel(&mut vcx, "sidebar", -20.);
    }
    let top = |vcx: &mut VisualTestContext| bounds(vcx, "channel-500").top();
    let before = top(&mut vcx);
    let room = VoiceRoom {
        channel: ch(10),
        started_at_ms: None,
        status: "Quiz night".into(),
        status_by: None,
    };
    let rooms = Arc::from([room]);
    apply(
        &models,
        &mut vcx,
        51,
        DeltaKind::VoiceRoomsChanged { rooms },
    );
    assert_eq!(top(&mut vcx), before);
    wheel(&mut vcx, "sidebar", 30.);
    assert!(shown(&mut vcx, "voice-room-status-10".into()));
    assert_eq!(top(&mut vcx), before + px(30.));
}

/// Each server's list is where the reader left it.
#[gpui::test]
fn the_channel_list_keeps_its_place_on_each_server(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    many_channels(&models, &mut vcx, 50);
    let other = SessionId::new(2).unwrap();
    let go = |vcx: &mut VisualTestContext, to| {
        let navigator = vcx.read(|cx| models.read(cx).navigator.clone());
        vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                n.open_server(to);
                cx.notify();
            })
        });
        vcx.run_until_parked();
    };
    let channels = |vcx: &mut VisualTestContext, of| {
        let mut channels = fixtures::channels().to_vec();
        channels.truncate(3);
        let kind = DeltaKind::ChannelTreeChanged {
            channels: channels.into(),
        };
        let group = DeltaGroup::new(of, Rev(60), vec![kind]);
        vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
        vcx.run_until_parked();
    };
    for _ in 0..20 {
        wheel(&mut vcx, "sidebar", -150.);
    }
    let first = (100..400).find(|n| shown(&mut vcx, format!("channel-{n}")));
    let place = |vcx: &mut VisualTestContext| {
        let name = format!("channel-{}", first.unwrap() + 5);
        vcx.debug_bounds(name.leak()).map(|b| b.top())
    };
    let before = place(&mut vcx);
    assert!(before.is_some());

    go(&mut vcx, other);
    channels(&mut vcx, other);
    assert!(shown(&mut vcx, "category-cat:1".into()), "from the start");
    go(&mut vcx, session());
    assert_eq!(place(&mut vcx), before);
}

/// How often the sidebar is drawn in the next three seconds.
fn draws(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> u64 {
    let count = |vcx: &VisualTestContext| vcx.read_entity(shell, |s, cx| s.draws(cx)[0]);
    let before = count(vcx);
    for _ in 0..3 {
        vcx.executor().advance_clock(Duration::from_secs(1));
        vcx.run_until_parked();
    }
    count(vcx) - before
}

/// The time on a voice channel's row ticks while somebody can see it.
#[gpui::test]
fn a_room_out_of_view_does_not_tick(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    vcx.update(|_, cx| fixtures::set_rooms(&models, session(), 60, cx));
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "voice-room-timer".into()));
    assert!(draws(&shell, &mut vcx) >= 3);

    vcx.deactivate_window();
    vcx.run_until_parked();
    assert!(draws(&shell, &mut vcx) >= 3, "beside the active window");

    many_channels(&models, &mut vcx, 500);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "voice-room-timer".into()));
    assert_eq!(draws(&shell, &mut vcx), 0, "below the rows in view");
}

fn message(n: i64) -> MessageId {
    MessageId::new(n).unwrap()
}

fn many_pins(channel: i64) -> Vec<Arc<MessageRow>> {
    let row = pinned(3);
    let of = |n| {
        let mut row = (*row).clone();
        (row.key, row.channel) = (MessageKey::Server(message(n)), ch(channel));
        Arc::new(row)
    };
    (1000..1120).map(of).collect()
}

/// 120 pins: the cards in view are built, and the last one can be unpinned.
#[gpui::test]
fn many_pins_build_the_cards_in_view(cx: &mut TestAppContext) {
    let (_, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = many_pins(fixtures::GENERAL);
    click(&mut vcx, "toggle-pins");
    let cards = built(&mut vcx, "pin-card", 0..120);
    assert!((3..30).contains(&cards), "{cards}");
    let (list, first) = (
        bounds(&mut vcx, "pins-panel-list"),
        bounds(&mut vcx, "pin-card-0"),
    );
    // As with a few: the same space around the cards.
    let gaps = [first.left() - list.left(), first.top() - list.top()];
    assert_eq!(gaps, [px(8.), px(8.)]);
    for _ in 0..90 {
        wheel(&mut vcx, "pins-panel-list", -150.);
    }
    assert!(!shown(&mut vcx, "pin-card-0".into()));
    let last = bounds(&mut vcx, "pin-card-119");
    assert_eq!(list.bottom() - last.bottom(), px(8.));
    click(&mut vcx, "pin-unpin-119");
    let (_, id, _) = sent.actions.borrow().last().unwrap().clone();
    assert_eq!(id, message(1119));
}

/// The line about pins of blocked people ends a long list too, and Show puts
/// them back in their places (UI-190).
#[gpui::test]
fn many_pins_say_what_is_left_out(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut pins = many_pins(fixtures::GENERAL);
    pins[0] = pinned(8);
    let blocked = pins[0].author;
    assert_ne!(blocked, pins[1].author);
    *sent.pins.borrow_mut() = pins;
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let users = [blocked].into();
            let kinds = vec![DeltaKind::BlocksChanged { users }];
            m.apply_group(DeltaGroup::new(session(), Rev(2), kinds), cx);
        });
    });
    click(&mut vcx, "toggle-pins");
    assert!(
        !shown(&mut vcx, "left-out".into()),
        "below the cards in view"
    );
    for _ in 0..90 {
        wheel(&mut vcx, "pins-panel-list", -150.);
    }
    let last = bounds(&mut vcx, "pin-card-118");
    assert!(bounds(&mut vcx, "left-out").top() >= last.bottom());
    click(&mut vcx, "left-out-show");
    assert!(!shown(&mut vcx, "left-out".into()));
    for _ in 0..90 {
        wheel(&mut vcx, "pins-panel-list", -150.);
    }
    assert!(shown(&mut vcx, "pin-card-119".into()));
}

#[gpui::test]
fn many_pins_of_a_thread_build_the_cards_in_view(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    *sent.pins.borrow_mut() = many_pins(50);
    thread_delta(&models, &mut vcx, 2, vec![map_vote(true)]);
    click(&mut vcx, "thread-chip-3");
    click(&mut vcx, "thread-pins-button");
    let cards = built(&mut vcx, "pin-card", 0..120);
    assert!((3..20).contains(&cards), "{cards}");
    assert_eq!(bounds(&mut vcx, "thread-pins").size.height, px(440.));
    for _ in 0..90 {
        wheel(&mut vcx, "thread-pins", -150.);
    }
    let gap = bounds(&mut vcx, "thread-pins").bottom() - bounds(&mut vcx, "pin-card-119").bottom();
    // Its edge of 1 px, then the space.
    assert_eq!(gap, px(13.));
}

/// 200 threads: the rows in view are built, and End goes to the last one.
#[gpui::test]
fn many_threads_build_the_rows_in_view(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    threads_on(&models, &mut vcx, 2);
    let threads: Vec<_> = (1000..1200).map(|n| (n, "Bug night", false)).collect();
    thread_list::answers(&sent, [thread_list::page(&threads, "")]);
    sent.thread_landing.set(Some(JumpLanding::Gone));
    click(&mut vcx, "toggle-threads");
    let rows = built(&mut vcx, "thread-row", 1000..1200);
    assert!((5..40).contains(&rows), "{rows}");
    tab_to(&shell, &mut vcx, "popout");
    press(&mut vcx, "end");
    assert!(!shown(&mut vcx, "thread-row-1000".into()));
    press(&mut vcx, "enter");
    assert_eq!(*sent.thread_reads.borrow(), [ch(1199)]);
}
