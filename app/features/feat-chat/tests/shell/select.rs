//! Selecting message text with the mouse (D-279).

use std::sync::Arc;

use gpui::{Modifiers, MouseButton, Point, point};
use owncord_client::types::{DeltaGroup, DeltaKind, MessageRow, Rev};

use super::*;

struct Rig {
    vcx: VisualTestContext,
    models: Entity<ViewModels>,
}

/// `general` with one row per text.
fn show(cx: &mut TestAppContext, texts: &[&str]) -> Rig {
    let (_, _, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut r = Rig { vcx, models };
    r.snapshot(9, fixtures::messages_with(fixtures::GENERAL, texts));
    r
}

impl Rig {
    fn snapshot(&mut self, rev: u64, rows: Arc<[Arc<MessageRow>]>) {
        let snapshot = DeltaKind::WindowSnapshot {
            window: WindowKey(ch(1)),
            rev: Rev(rev),
            rows,
            stale: false,
        };
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| {
                m.apply_group(DeltaGroup::new(session(), Rev(rev), vec![snapshot]), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    /// The text of row `ix`: its first pixels, and far past its end.
    fn ends(&mut self, ix: usize) -> (Point<Pixels>, Point<Pixels>) {
        let name: &'static str = Box::leak(format!("message-body-{ix}").into_boxed_str());
        let b = bounds(&mut self.vcx, name);
        let y = b.center().y;
        (point(b.left() + px(1.), y), point(b.right() - px(2.), y))
    }

    fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
        let none = Modifiers::default();
        self.vcx.simulate_mouse_down(from, MouseButton::Left, none);
        self.vcx.simulate_mouse_move(to, MouseButton::Left, none);
        self.vcx.simulate_mouse_up(to, MouseButton::Left, none);
        self.vcx.run_until_parked();
    }

    /// What Ctrl+C puts on the clipboard.
    fn copy(&mut self) -> Option<String> {
        self.vcx.simulate_keystrokes("ctrl-c");
        self.vcx.run_until_parked();
        self.vcx
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|c| c.text())
    }
}

#[gpui::test]
fn a_drag_selects_across_messages_and_ctrl_c_copies(cx: &mut TestAppContext) {
    let mut r = show(cx, &["one **two**", "three", "four"]);
    assert_eq!(r.copy(), None);
    let (from, to) = (r.ends(0).0, r.ends(1).1);
    r.drag(from, to);
    assert_eq!(r.copy().as_deref(), Some("one two\nthree"));
}

/// Rows that go above move the others up; the selection stays with its text.
#[gpui::test]
fn a_selection_stays_with_its_message(cx: &mut TestAppContext) {
    let texts = ["one", "two", "three"];
    let mut r = show(cx, &texts);
    let (from, to) = r.ends(1);
    r.drag(from, to);
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts)[1..].into();
    r.snapshot(10, rows);
    assert_eq!(r.copy().as_deref(), Some("two"));
}

/// Selecting a link's words does not follow it; a click does.
#[gpui::test]
fn a_drag_over_a_link_does_not_open_it(cx: &mut TestAppContext) {
    let mut r = show(cx, &["#games"]);
    let from = r.ends(0).0;
    r.drag(from, point(from.x + px(30.), from.y));
    assert!(r.copy().unwrap().starts_with("#ga"));
    let here = |r: &mut Rig| {
        r.vcx
            .update(|_, cx| r.models.read(cx).navigator.read(cx).main_channel())
    };
    assert_eq!(here(&mut r), Some(ch(1)));
    let on = point(from.x + px(8.), from.y);
    r.vcx.simulate_click(on, Modifiers::default());
    r.vcx.run_until_parked();
    assert_eq!(here(&mut r), Some(ch(2)));
}
