//! Moving channels and categories in the sidebar (UI-111).

use super::categories::{LIST, cat, categories};
use super::server_buttons::hold;
use super::*;
use gpui::{Modifiers, MouseButton, Pixels, Point};
use owncord_client::ChannelError;
use owncord_client::types::{ChannelCategory, ChannelOp, ChannelPlace};
use owncord_viewmodel::Right;

fn at(vcx: &mut VisualTestContext, name: &'static str, share: f32) -> Point<Pixels> {
    let b = bounds(vcx, name);
    gpui::point(b.center().x, b.top() + b.size.height * share)
}

/// Picks up `from` and holds it over `to`.
fn carry(vcx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    let (left, none) = (MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_down(from, left, none);
    vcx.simulate_mouse_move(from + gpui::point(px(4.), px(4.)), left, none);
    vcx.simulate_mouse_move(to, left, none);
    vcx.simulate_mouse_move(to, left, none);
    vcx.run_until_parked();
}

fn release(vcx: &mut VisualTestContext, at: Point<Pixels>) {
    vcx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    vcx.run_until_parked();
}

/// Drags files over the window.
fn files_over(vcx: &mut VisualTestContext, at: Point<Pixels>) {
    let paths = gpui::ExternalPaths(vec!["a.png".into()].into());
    vcx.simulate_event(gpui::FileDropEvent::Entered {
        position: at,
        paths,
    });
    vcx.run_until_parked();
}

fn moved(sent: &Sent) -> Vec<(i64, ChannelCategory)> {
    let ops = sent.managed.take();
    let places = ops.into_iter().flat_map(|op| match op {
        ChannelOp::MoveChannels { places } => places,
        other => panic!("{other:?}"),
    });
    places
        .map(|p: ChannelPlace| (p.channel.get(), p.category))
        .collect()
}

fn order(vcx: &mut VisualTestContext, names: [&'static str; 3]) -> bool {
    names.map(|n| bounds(vcx, n).top()).is_sorted()
}

/// Move Down shows at once and goes back when the server refuses it.
#[gpui::test]
fn a_menu_step_shows_at_once(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let menu = |vcx: &mut VisualTestContext| {
        shell.read_with(vcx, |s, cx| s.channel_menu(ChannelId::new(2).unwrap(), cx))
    };
    assert!(!labels(&menu(&mut vcx)).contains(&"Move down".into()));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    let items = menu(&mut vcx);
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::Forbidden));
    let step = items
        .iter()
        .find(|i| labels(std::slice::from_ref(i)) == ["Move down"]);
    assert!(step.unwrap().is_enabled());
    let start = ["channel-2", "channel-3", "channel-4"];
    assert!(order(&mut vcx, start));
    choose(&mut vcx, &items, &["Move down"]);
    assert!(!moved(&sent).is_empty());
    assert!(order(&mut vcx, start), "refused, so back");
    choose(&mut vcx, &items, &["Move down"]);
    assert!(order(&mut vcx, ["channel-3", "channel-2", "channel-4"]));
    // The server took it and never says so: its own order is back.
    let wait = std::time::Duration::from_secs(3);
    vcx.executor().advance_clock(wait);
    vcx.run_until_parked();
    assert!(order(&mut vcx, start));
}

/// A row dragged onto the upper half of another lands above it; the line
/// says so first. Escape and a place it cannot go change nothing.
#[gpui::test]
fn a_dragged_channel_lands_at_the_line(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let (from, to) = (
        at(&mut vcx, "channel-4", 0.5),
        at(&mut vcx, "channel-2", 0.2),
    );
    carry(&mut vcx, from, to);
    assert!(vcx.debug_bounds("channel-drag").is_none(), "no right to");
    release(&mut vcx, to);

    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    carry(&mut vcx, from, to);
    assert!(vcx.debug_bounds("channel-drag").is_some());
    let line = bounds(&mut vcx, "drop-line").center().y;
    let row = bounds(&mut vcx, "channel-2");
    assert!((line - row.top()).abs() < px(4.), "{line:?} {row:?}");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("drop-line").is_none());
    release(&mut vcx, to);
    assert!(sent.managed.borrow().is_empty(), "put back");
    // The next thing dragged over the window is not that row.
    files_over(&mut vcx, to);
    assert!(vcx.debug_bounds("drop-line").is_none(), "an old line");
    vcx.simulate_event(gpui::FileDropEvent::Exited);

    // Text above voice, whatever the pointer says.
    let voice = at(&mut vcx, "category-cat:2", 0.5);
    carry(&mut vcx, from, to);
    release(&mut vcx, to);
    let same = ChannelCategory::Same;
    assert!(moved(&sent).contains(&(4, same)));
    assert!(order(&mut vcx, ["channel-1", "channel-4", "channel-2"]));

    // Onto another category's header: into that category.
    let from = at(&mut vcx, "channel-3", 0.5);
    carry(&mut vcx, from, voice);
    release(&mut vcx, voice);
    assert!(moved(&sent).contains(&(3, ChannelCategory::Is(cat(2)))));
    let header = bounds(&mut vcx, "category-cat:2").top();
    assert!(bounds(&mut vcx, "channel-3").top() > header);
}

/// A category goes where its header is dropped, and moves when the server
/// says so. A right lost while it is in the air drops nothing.
#[gpui::test]
fn a_dragged_category_asks_for_the_order(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    let from = at(&mut vcx, "category-cat:2", 0.5);
    let to = at(&mut vcx, "category-cat:1", 0.2);
    carry(&mut vcx, from, to);
    assert!(vcx.debug_bounds("drop-line").is_some());
    release(&mut vcx, to);
    let order = [2, 1, 9].map(cat).into();
    assert_eq!(sent.managed.take(), [ChannelOp::OrderCategories { order }]);

    carry(&mut vcx, from, to);
    hold(&models, &mut vcx, 72, &[]);
    release(&mut vcx, to);
    assert!(sent.managed.borrow().is_empty());
}

/// The header of an empty category takes what is dropped on it, and another server shown in
/// the meantime takes nothing.
#[gpui::test]
fn a_drop_belongs_to_its_group_and_server(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    let from = at(&mut vcx, "channel-4", 0.5);
    let to = at(&mut vcx, "category-cat:9", 0.5);
    carry(&mut vcx, from, to);
    release(&mut vcx, to);
    assert_eq!(moved(&sent), [(4, ChannelCategory::Is(cat(9)))]);

    let from = at(&mut vcx, "channel-2", 0.5);
    let to = at(&mut vcx, "category-cat:2", 0.5);
    carry(&mut vcx, from, to);
    assert!(vcx.debug_bounds("drop-line").is_some());
    let navigator = vcx.read(|cx| models.read(cx).navigator.clone());
    vcx.update(|_, cx| {
        navigator.update(cx, |n, cx| {
            n.open_server(SessionId::new(2).unwrap());
            cx.notify();
        });
    });
    release(&mut vcx, to);
    assert!(sent.managed.borrow().is_empty());
}
