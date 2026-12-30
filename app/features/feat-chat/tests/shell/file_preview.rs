//! The start of a text file in its card (UI-210).

use owncord_client::images::{BoxFuture, TransportError};
use owncord_client::text_files::TextFetch;

use super::*;

/// A server whose every text file holds these bytes.
struct Holds(Vec<u8>);

impl TextFetch for Holds {
    fn head(
        &self,
        session: SessionId,
        _: String,
        _: usize,
    ) -> BoxFuture<'_, Result<Vec<u8>, TransportError>> {
        assert_eq!(session, super::session());
        Box::pin(async { Ok(self.0.clone()) })
    }
}

/// The shell with a file `notes.rs` holding `bytes` on its last message.
fn with_file(cx: &mut TestAppContext, bytes: Vec<u8>) -> VisualTestContext {
    let (_, mut vcx, _, _, _) = with_pictures(cx, "trip", &["notes.rs"], 0);
    vcx.update(|window, cx| {
        owncord_services::init_text_files(Arc::new(Holds(bytes)), cx);
        window.refresh();
    });
    vcx
}

fn lines(n: usize) -> Vec<u8> {
    "fn main() {}\n".repeat(n).into_bytes()
}

fn height(vcx: &mut VisualTestContext) -> Pixels {
    bounds(vcx, "file-preview-code-12-0").size.height
}

#[gpui::test]
fn a_text_file_shows_six_lines_until_it_is_unfolded(cx: &mut TestAppContext) {
    let mut vcx = with_file(cx, lines(10));
    assert!(drawn_soon(&mut vcx, "file-preview-toggle-12-0"));
    let folded = height(&mut vcx);
    click(&mut vcx, "file-preview-toggle-12-0");
    assert!(height(&mut vcx) > folded);
    click(&mut vcx, "file-preview-toggle-12-0");
    assert_eq!(height(&mut vcx), folded);
}

#[gpui::test]
fn a_short_file_has_nothing_to_unfold(cx: &mut TestAppContext) {
    let mut vcx = with_file(cx, lines(6));
    assert!(drawn_soon(&mut vcx, "file-preview-code-12-0"));
    assert!(vcx.debug_bounds("file-preview-toggle-12-0").is_none());
}

/// Edge case: the name says text, the bytes do not.
#[gpui::test]
fn a_file_that_is_no_text_keeps_the_plain_card(cx: &mut TestAppContext) {
    let mut vcx = with_file(cx, b"MZ\0\x01".to_vec());
    assert!(drawn_soon(&mut vcx, "file-card-12-0"));
    assert!(vcx.debug_bounds("file-preview-12-0").is_none());
}

/// A file of 200 lines, unfolded.
fn unfolded(cx: &mut TestAppContext) -> VisualTestContext {
    let mut vcx = with_file(cx, lines(200));
    assert!(drawn_soon(&mut vcx, "file-preview-toggle-12-0"));
    click(&mut vcx, "file-preview-toggle-12-0");
    vcx
}

/// Turns the wheel over the code and says where the card is then.
fn wheel(vcx: &mut VisualTestContext, delta: gpui::ScrollDelta) -> Pixels {
    let at = bounds(vcx, "file-preview-code-12-0").center();
    vcx.simulate_event(gpui::ScrollEvent {
        position: at,
        delta,
        ..Default::default()
    });
    vcx.run_until_parked();
    bounds(vcx, "file-preview-12-0").top()
}

fn pixels(x: f32, y: f32) -> gpui::ScrollDelta {
    gpui::ScrollDelta::Pixels(gpui::point(px(x), px(y)))
}

/// Edge case: the wheel over an unfolded file scrolls the file, and the
/// messages only once the file is at its end.
#[gpui::test]
fn the_wheel_scrolls_an_unfolded_file_before_the_messages(cx: &mut TestAppContext) {
    let mut vcx = unfolded(cx);
    let top = bounds(&mut vcx, "file-preview-12-0").top();
    let by = |vcx: &mut VisualTestContext, y: f32| wheel(vcx, pixels(0., y));
    assert_eq!(by(&mut vcx, -100.), top, "the file moved, not the list");
    assert_eq!(by(&mut vcx, 100.), top, "back to its first line");
    assert_ne!(by(&mut vcx, 100.), top, "the list takes over");
}

/// A mouse wheel counts in lines, not pixels.
#[gpui::test]
fn a_wheel_that_counts_lines_is_handed_on_too(cx: &mut TestAppContext) {
    let mut vcx = unfolded(cx);
    let top = bounds(&mut vcx, "file-preview-12-0").top();
    let notch = gpui::ScrollDelta::Lines(gpui::point(0., 3.));
    assert_ne!(wheel(&mut vcx, notch), top, "the file is at its first line");
}

#[gpui::test]
fn a_sideways_wheel_leaves_the_lines_where_they_are(cx: &mut TestAppContext) {
    let mut vcx = unfolded(cx);
    let top = bounds(&mut vcx, "file-preview-numbers-12-0").top();
    wheel(&mut vcx, pixels(-100., 0.));
    assert_eq!(bounds(&mut vcx, "file-preview-numbers-12-0").top(), top);
}

#[gpui::test]
fn streamer_mode_hides_an_invite_in_a_file(cx: &mut TestAppContext) {
    let mut vcx = with_file(cx, b"owncord://invite/abc?host=chat.example.org\n".to_vec());
    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    assert!(drawn_soon(&mut vcx, "file-preview-text-12-0"));
    let b = bounds(&mut vcx, "file-preview-text-12-0");
    let none = gpui::Modifiers::default();
    let left = gpui::MouseButton::Left;
    let from = b.origin + gpui::point(px(9.), px(20.));
    let to = b.bottom_right() - gpui::point(px(2.), px(2.));
    vcx.simulate_mouse_down(from, left, none);
    vcx.simulate_mouse_move(to, left, none);
    vcx.simulate_mouse_up(to, left, none);
    vcx.simulate_keystrokes("ctrl-c");
    vcx.run_until_parked();
    let copied = vcx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let copied = copied.expect("the line was selected");
    assert!(!copied.contains("chat.example.org"), "{copied}");
}
