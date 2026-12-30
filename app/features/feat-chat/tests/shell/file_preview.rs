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

/// Edge case: the wheel over an unfolded file scrolls the file, and the
/// messages only once the file is at its end.
#[gpui::test]
fn the_wheel_scrolls_an_unfolded_file_before_the_messages(cx: &mut TestAppContext) {
    let mut vcx = with_file(cx, lines(200));
    assert!(drawn_soon(&mut vcx, "file-preview-toggle-12-0"));
    click(&mut vcx, "file-preview-toggle-12-0");
    let wheel = |vcx: &mut VisualTestContext, by: f32| {
        let at = bounds(vcx, "file-preview-code-12-0").center();
        vcx.simulate_event(gpui::ScrollEvent {
            position: at,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(by))),
            ..Default::default()
        });
        vcx.run_until_parked();
        bounds(vcx, "file-preview-12-0").top()
    };
    let top = bounds(&mut vcx, "file-preview-12-0").top();
    assert_eq!(wheel(&mut vcx, -100.), top, "the file moved, not the list");
    assert_eq!(wheel(&mut vcx, 100.), top, "back to its first line");
    assert_ne!(wheel(&mut vcx, 100.), top, "the list takes over");
}
