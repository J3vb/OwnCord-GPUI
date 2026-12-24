//! Ctrl+V in a message box.

#![allow(
    clippy::unwrap_used,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use gpui::{
    AppContext as _, ClipboardItem, Context, ImageFormat, IntoElement, OfferedImage, Render, Task,
    TestAppContext, VisualTestContext, Window, px, size,
};
use owncord_ui::{ComposerEditor, Key, Text};

/// A message box that takes neither files nor pictures.
struct Host(ComposerEditor);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let room = (px(0.), px(0.));
        (self.0).render_with("composer".into(), room, |_, _, cx| {
            // A second read of the clipboard would find this.
            cx.write_to_clipboard(ClipboardItem::new_string("later".into()));
            false
        })
    }
}

fn open(cx: &mut TestAppContext) -> (ComposerEditor, VisualTestContext) {
    owncord_ui::testing::init(cx);
    let (host, _, vcx) =
        owncord_ui::testing::open_window(cx, size(px(400.), px(300.)), |window, cx| {
            let composer = ComposerEditor::new(Text::new(Key::EditLabel), window, cx);
            composer.focus(window, cx);
            cx.new(|_| Host(composer))
        });
    let composer = vcx.read_entity(&host, |h, _| h.0.clone());
    vcx.run_until_parked();
    (composer, vcx)
}

fn paste(text: &str, vcx: &mut VisualTestContext) {
    vcx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    vcx.simulate_keystrokes("ctrl-v");
}

/// The text is read once, lands over the selection, and goes and comes back
/// in one step.
#[gpui::test]
fn a_pasted_text_is_one_step(cx: &mut TestAppContext) {
    let (composer, mut vcx) = open(cx);
    let text = |vcx: &mut VisualTestContext| vcx.update(|_, cx| composer.value(cx));
    vcx.simulate_input("say ");
    paste("one\ntwo", &mut vcx);
    assert_eq!(text(&mut vcx), "say one\ntwo");
    vcx.simulate_input("!");
    assert_eq!(text(&mut vcx), "say one\ntwo!", "the caret is behind it");
    vcx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&mut vcx), "say one\ntwo");
    vcx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&mut vcx), "say ");
    vcx.simulate_keystrokes("ctrl-a");
    paste("all", &mut vcx);
    assert_eq!(text(&mut vcx), "all");
    vcx.simulate_keystrokes("ctrl-z");
    assert_eq!(text(&mut vcx), "say ");
}

/// Nothing but a picture is on the clipboard, and the box does not take it.
#[gpui::test]
fn a_clipboard_without_text_is_read_once(cx: &mut TestAppContext) {
    let (composer, mut vcx) = open(cx);
    vcx.offer_image(OfferedImage {
        format: ImageFormat::Png,
        image: Task::ready(None),
    });
    vcx.simulate_keystrokes("ctrl-v");
    assert_eq!(vcx.update(|_, cx| composer.value(cx)), "");
}

#[gpui::test]
fn a_locked_box_takes_no_paste(cx: &mut TestAppContext) {
    let (composer, mut vcx) = open(cx);
    vcx.simulate_input("mine");
    vcx.update(|window, cx| composer.set_locked(true, window, cx));
    vcx.run_until_parked();
    paste("more", &mut vcx);
    assert_eq!(vcx.update(|_, cx| composer.value(cx)), "mine");
}
