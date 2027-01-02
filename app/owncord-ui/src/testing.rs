//! Test helpers for feature crates (behind `test-support`): a window whose
//! root hosts the kit's layers, as in the app.

use std::time::Duration;

use gpui::{
    App, Entity, KeyDownEvent, KeyUpEvent, Keystroke, Pixels, Render, Size, TestAppContext,
    VisualTestContext, Window, WindowHandle,
};
use owncord_client::test_support::{FakePictures, video_channel};
use owncord_client::types::{Picture, PictureSize, VideoViews};

use crate::kit::Root;
use crate::qr::{QUIET, QrCode};

/// Initialises the UI layer in a test app.
pub fn init(cx: &mut TestAppContext) {
    cx.update(crate::init);
}

/// Opens a test window of `size` with `build`'s view inside a kit root, and
/// returns the view and a visual context for it.
pub fn open_window<V: Render>(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> (Entity<V>, WindowHandle<Root>, VisualTestContext) {
    let mut content = None;
    let handle = cx.open_window(size, |window, cx| {
        let view = build(window, cx);
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    let vcx = VisualTestContext::from_window(handle.into(), cx);
    #[expect(
        clippy::expect_used,
        reason = "the window ran its builder synchronously"
    )]
    let view = content.expect("the window ran its builder");
    (view, handle, vcx)
}

/// `key` goes down: again and again while it is held.
pub fn key_down(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(KeyDownEvent {
        keystroke: keystroke(key),
        is_held: false,
        prefer_character_input: false,
    });
    vcx.run_until_parked();
}

/// `key` goes up, which is when a button is clicked with it.
pub fn key_up(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_event(KeyUpEvent {
        keystroke: keystroke(key),
    });
    vcx.run_until_parked();
}

/// `key` is pressed and let go, as on a keyboard. `simulate_keystrokes` only
/// presses, and types a line break for Enter (G-601).
pub fn press(vcx: &mut VisualTestContext, key: &'static str) {
    key_down(vcx, key);
    key_up(vcx, key);
}

#[expect(clippy::expect_used, reason = "a test names a key that exists")]
fn keystroke(key: &'static str) -> Keystroke {
    Keystroke::parse(key).expect("the name of a key")
}

/// What a camera sees that looks at a code with `text`: `width` by `height`
/// pixels of four bytes, the code in the middle and half as large.
#[expect(clippy::expect_used, reason = "a test gives a text that fits")]
pub fn pictured(text: &str, width: usize, height: usize) -> Vec<u8> {
    let code = QrCode::new(text).expect("a text that fits");
    let scale = (width.min(height) / 2 / code.modules()).max(1);
    let side = code.modules() * scale;
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let mut bgra = vec![90; width * height * 4];
    let mut paint = |row: usize, from: usize, modules: usize, shade: u8| {
        for y in top + row * scale..top + (row + 1) * scale {
            let at = (y * width + left + from * scale) * 4;
            bgra[at..at + modules * scale * 4].fill(shade);
        }
    };
    for row in 0..code.modules() {
        paint(row, 0, code.modules(), 235);
    }
    for (row, from, length) in code.runs() {
        paint(QUIET + row, QUIET + from, length, 25);
    }
    bgra
}

/// The camera of a phone that is held in front of codes.
pub struct ScannedCamera(FakePictures);

impl ScannedCamera {
    /// The camera, and where the app gets its pictures.
    pub fn new() -> (Self, VideoViews) {
        let (views, stage) = video_channel();
        drop(stage);
        (Self(FakePictures::new(&views)), views)
    }

    /// It sees a code with `text`. The app reads a picture at its next look,
    /// within half a second.
    pub fn sees(&mut self, text: &str, vcx: &mut VisualTestContext) {
        let size = PictureSize {
            width: 480,
            height: 640,
        };
        let bgra = pictured(text, 480, 640);
        self.0.scan(Picture { size, bgra });
        for _ in 0..2 {
            self.0.step();
            vcx.run_until_parked();
            vcx.executor().advance_clock(Duration::from_millis(250));
            vcx.run_until_parked();
        }
    }
}

/// Runs `turn`, which opens something and closes it again, and fails when the
/// second and third time leave more views than there were. The first time makes
/// what stays on purpose. It counts only in a build with `GPUI_LEAK_DETECTION`
/// set, as in CI (D-555).
pub fn leaves_nothing_behind(cx: &mut TestAppContext, mut turn: impl FnMut(&mut TestAppContext)) {
    // Long enough for what fades out and for what waits before it saves.
    let mut after_a_turn = || {
        turn(cx);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        cx.update(|cx| cx.alive_entities())
    };
    let before = after_a_turn();
    after_a_turn();
    let mut more = after_a_turn();
    more.retain(|name, count| *count > before.get(name).copied().unwrap_or(0));
    assert!(more.is_empty(), "left behind: {more:#?}, of {before:#?}");
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use gpui::{AppContext as _, Context, IntoElement, Subscription, px, size};

    use super::*;
    use crate::{FieldEvent, TextField};

    struct Form {
        field: TextField,
        heard: Vec<&'static str>,
        _heard: Subscription,
    }

    impl Render for Form {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.field.render("field".into())
        }
    }

    /// The line break is the test helper's, not the keyboard's (G-601).
    #[gpui::test]
    fn enter_as_on_a_keyboard_changes_no_field(cx: &mut TestAppContext) {
        init(cx);
        let (form, _, mut vcx) = open_window(cx, size(px(400.), px(200.)), |window, cx| {
            cx.new(|cx| {
                let field = TextField::plain(false, window, cx);
                field.focus(window, cx);
                let heard = field.subscribe(window, cx, |form: &mut Form, ev, _, _| {
                    form.heard.push(match ev {
                        FieldEvent::Changed => "changed",
                        FieldEvent::Submit => "submit",
                    });
                });
                Form {
                    field,
                    heard: Vec::new(),
                    _heard: heard,
                }
            })
        });
        vcx.run_until_parked();
        press(&mut vcx, "enter");
        form.update(&mut vcx, |f, _| assert_eq!(f.heard, ["submit"]));
        vcx.simulate_keystrokes("enter");
        vcx.run_until_parked();
        form.update(&mut vcx, |f, _| {
            assert_eq!(f.heard, ["submit", "submit", "changed"]);
        });
    }

    struct Held(Option<Entity<Held>>);

    /// Views that hold each other stay for as long as the app runs.
    #[gpui::test]
    fn views_that_hold_each_other_are_found(cx: &mut TestAppContext) {
        let _first = cx.new(|_| Held(None));
        let alive = cx.update(|cx| cx.alive_entities());
        let detects = Some(()).filter(|()| !alive.is_empty());
        if owncord_testutil::needs("build with GPUI_LEAK_DETECTION", detects).is_none() {
            return;
        }
        let found = catch_unwind(AssertUnwindSafe(|| {
            leaves_nothing_behind(cx, |cx| {
                let one = cx.new(|_| Held(None));
                let two = cx.new(|_| Held(Some(one.clone())));
                one.update(cx, |one, _| one.0 = Some(two));
            });
        }));
        assert!(found.is_err());
    }
}
