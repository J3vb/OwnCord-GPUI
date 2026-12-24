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

/// A right click on a message with part of it selected offers Copy, over
/// Copy Text. A selection that reaches into another message, or is in
/// another one, is not this message's to copy.
#[gpui::test]
fn the_menu_copies_the_selected_part(cx: &mut TestAppContext) {
    let (shell, _, vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut r = Rig { vcx, models };
    let rows = fixtures::messages_with(fixtures::GENERAL, &["one two", "three", "four"]);
    r.snapshot(9, Arc::clone(&rows));
    // Picks what stands where Copy Text does without a selection.
    let pick = |r: &mut Rig, from: Point<Pixels>, to: Point<Pixels>, on: usize| {
        r.vcx.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        });
        r.drag(from, to);
        let weak = shell.downgrade();
        let row = &rows[on];
        let menu = (r.vcx).read_entity(&shell, |s, cx| s.message_menu(&weak, row, cx));
        let downs = menu
            .iter()
            .take_while(|i| i.label() != "Copy text")
            .filter(|i| !i.is_separator())
            .count();
        right_click(
            &mut r.vcx,
            ["message-row-0", "message-row-1", "message-row-2"][on],
        );
        // The row of quick reactions is the first stop.
        for _ in 0..=downs + 1 {
            r.vcx.simulate_keystrokes("down");
        }
        r.vcx.simulate_keystrokes("enter");
        r.vcx.run_until_parked();
        r.vcx
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|c| c.text())
            .unwrap()
    };
    let (start, end) = r.ends(0);
    let part = pick(&mut r, start, point(start.x + px(30.), start.y), 0);
    assert!(
        !part.is_empty() && part != "one two" && "one two".starts_with(&part),
        "{part:?}"
    );
    let other = r.ends(1);
    assert_eq!(pick(&mut r, start, end, 1), "three", "selected elsewhere");
    assert_eq!(pick(&mut r, start, other.1, 1), "three", "two messages");
    assert_eq!(pick(&mut r, start, other.1, 0), "one two");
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

/// The button of a code block says for a moment that it copied.
#[gpui::test]
fn a_code_block_says_it_copied(cx: &mut TestAppContext) {
    let mut r = show(cx, &["```\nlet x = 1;\n```"]);
    hover(&mut r.vcx, "message-body-0");
    let button = bounds(&mut r.vcx, "code-copy");
    r.vcx.simulate_click(button.center(), Modifiers::default());
    r.vcx.run_until_parked();
    let clip = r.vcx.update(|_, cx| cx.read_from_clipboard());
    assert_eq!(clip.and_then(|c| c.text()).as_deref(), Some("let x = 1;"));
    assert!(r.vcx.debug_bounds("code-copied").is_some());
    r.vcx
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    r.vcx.run_until_parked();
    assert!(r.vcx.debug_bounds("code-copied").is_none());
}

/// What a tooltip says is what the pointer is on, also when the pointer went
/// from one part straight to the next and stands still there. Only the part
/// under the pointer has an area, however many there are.
#[gpui::test]
fn a_mention_has_its_own_tooltip(cx: &mut TestAppContext) {
    let many = "#games ".repeat(500);
    let mut r = show(cx, &[&many, "see #games, <t:0:F> for more"]);
    let body = bounds(&mut r.vcx, "message-body-1");
    assert!(r.vcx.debug_bounds("span-tip").is_none());

    let none = Modifiers::default();
    let mut areas = Vec::new();
    let mut x = body.left() + px(1.);
    while x < body.right() {
        let at = point(x, body.center().y);
        r.vcx.simulate_mouse_move(at, None, none);
        r.vcx.run_until_parked();
        if let Some(area) = r.vcx.debug_bounds("span-tip")
            && area.contains(&at)
            && !areas.contains(&area)
        {
            areas.push(area);
        }
        x += px(4.);
    }
    let [channel, time] = areas[..] else {
        panic!("{areas:?}");
    };
    assert!(channel.left() > body.left() && channel.right() < time.left());

    let mut shows = |at: Bounds<Pixels>, tip: &'static str| {
        r.vcx.simulate_mouse_move(at.center(), None, none);
        r.vcx.run_until_parked();
        assert!(r.vcx.debug_bounds(tip).is_none(), "{tip}");
        r.vcx
            .executor()
            .advance_clock(std::time::Duration::from_secs(1));
        r.vcx.run_until_parked();
        assert!(r.vcx.debug_bounds(tip).is_some(), "{tip}");
    };
    shows(channel, "tooltip: Go to #games");
    shows(time, "tooltip: Thursday, January 1, 1970 at 00:00");
    assert!(r.vcx.debug_bounds("tooltip: Go to #games").is_none());
}
