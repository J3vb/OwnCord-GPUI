//! Long lists of the window: only the rows in view are built, and the wheel
//! and the keyboard reach all of them.

use owncord_client::types::DeltaKind;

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
    let mut channels = fixtures::channels().to_vec();
    let games = channels.iter().position(|c| c.id == ch(2)).unwrap();
    let more = (100..400).map(|n| {
        let mut row = (*channels[games]).clone();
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

/// Rows keep the distance they have in a list that is built as a whole, where
/// the space below one and above the next overlap.
#[gpui::test]
fn the_rows_of_the_channel_list_stand_one_pixel_apart(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let gap = |vcx: &mut VisualTestContext, above, below| {
        bounds(vcx, below).top() - bounds(vcx, above).bottom()
    };
    assert_eq!(gap(&mut vcx, "participant-3", "channel-11"), px(1.));
    many_channels(&models, &mut vcx, 50);
    assert_eq!(gap(&mut vcx, "channel-100", "channel-101"), px(1.));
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
    assert_eq!(draws(&shell, &mut vcx), 0, "behind another window");
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(draws(&shell, &mut vcx) >= 3, "back again");

    many_channels(&models, &mut vcx, 500);
    vcx.executor().advance_clock(Duration::from_secs(1));
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "voice-room-timer".into()));
    assert_eq!(draws(&shell, &mut vcx), 0, "below the rows in view");
}
