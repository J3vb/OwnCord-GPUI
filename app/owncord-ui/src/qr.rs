//! A QR code, encoded by the `qrcode` crate and drawn as squares: dark on
//! white in every theme, with the quiet zone scanners need. With the texts
//! beside a code that signs a device in, and the camera that reads one.

mod read;
mod scan_for;
mod scanner;

use std::time::Duration;

use gpui::{
    App, Bounds, Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, Styled as _, StyledText, Task, canvas, div, fill,
    point, px, relative, size, white,
};
use qrcode::{Color, QrCode as Encoded};

pub use self::scan_for::{OpenScanner, ScanFor};
pub use self::scanner::Scanner;
use crate::{Key, Text, Theme};

/// Empty modules around the code (the standard's quiet zone).
pub(crate) const QUIET: usize = 4;

/// An encoded code.
#[derive(Clone)]
pub struct QrCode {
    side: usize,
    dark: Vec<bool>,
}

impl std::fmt::Debug for QrCode {
    // The code is its content: a two-factor secret must not reach a log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QrCode")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

impl QrCode {
    /// `text` as a code; `None` when it is too long for one.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let code = Encoded::new(text).ok()?;
        Some(Self {
            side: code.width(),
            dark: code
                .to_colors()
                .into_iter()
                .map(|c| c == Color::Dark)
                .collect(),
        })
    }

    /// Modules along one side, the quiet zone included.
    #[must_use]
    pub fn modules(&self) -> usize {
        self.side + 2 * QUIET
    }

    /// The runs of dark modules, as (row, first column, length): one square
    /// each would leave hairlines between them.
    pub(crate) fn runs(&self) -> Vec<(usize, usize, usize)> {
        let mut runs = Vec::new();
        for (y, row) in self.dark.chunks(self.side).enumerate() {
            let mut x = 0;
            for group in row.chunk_by(|a, b| a == b) {
                if group.first() == Some(&true) {
                    runs.push((y, x, group.len()));
                }
                x += group.len();
            }
        }
        runs
    }

    /// The element, about `side` wide: each module is a whole number of
    /// device pixels, so the edges stay sharp.
    pub fn render(&self, side: Pixels) -> impl IntoElement + use<> {
        let (runs, modules) = (self.runs(), self.modules());
        canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                window.paint_quad(fill(bounds, white()));
                let scale = window.scale_factor();
                let module =
                    (f32::from(bounds.size.width) * scale / modules as f32).floor() / scale;
                let used = module * modules as f32;
                let inset = (f32::from(bounds.size.width) - used) / 2.;
                let at = |n: usize| px(inset + module * (n + QUIET) as f32);
                for &(y, x, len) in &runs {
                    let origin = bounds.origin + point(at(x), at(y));
                    let area = size(px(module * len as f32), px(module));
                    window.paint_quad(fill(Bounds::new(origin, area), gpui::black()));
                }
            },
        )
        .size(side)
        .line_height(relative(1.))
    }
}

/// Draws the view again each second, for the time left of a code, as long as
/// the task is held.
pub fn count_down<V: 'static>(cx: &mut Context<V>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
        }
    })
}

/// The white card of a sign-in code, `side` wide: the code, or nothing yet.
pub fn card(code: Option<&QrCode>, side: Pixels, cx: &App) -> impl IntoElement + use<> {
    let edge = px(8.);
    div()
        .debug_selector(|| "qr-card".into())
        .flex_none()
        .size(side)
        .p(edge)
        .rounded(Theme::of(cx).radius.md)
        .bg(white())
        .children(code.map(|c| c.render(side - edge * 2.)))
}

/// In place of a [`card`] that must not be seen now, with the reason in
/// `text`.
pub fn covered(text: Key, side: Pixels, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "qr-covered".into())
        .flex_none()
        .size(side)
        .p(t.space.s4)
        .rounded(t.radius.md)
        .bg(t.colors.bg_tertiary)
        .flex()
        .items_center()
        .text_center()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        // As wide as the box, or it would stay one line.
        .child(div().w_full().child(Text::new(text).resolve()))
}

/// The sentence `key` about a code, with the phone's button in it standing
/// out.
pub fn steps(key: Key, cx: &App) -> StyledText {
    let button = Text::new(Key::QrScanButton).resolve();
    let text = Text::new(key).resolve();
    let named = text.find(&*button).map(|at| at..at + button.len());
    let style = HighlightStyle {
        color: Some(Theme::of(cx).colors.header_primary),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(text).with_highlights(named.map(|r| (r, style)))
}

/// The time a code has left, as "1:42".
#[must_use]
pub fn time_left(left: Duration) -> SharedString {
    // A second that began counts, so it ends at 0:00.
    let secs = left.as_millis().div_ceil(1000);
    format!("{}:{:02}", secs / 60, secs % 60).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_ends_at_zero() {
        for (ms, text) in [
            (120_000, "2:00"),
            (101_500, "1:42"),
            (900, "0:01"),
            (0, "0:00"),
        ] {
            assert_eq!(time_left(Duration::from_millis(ms)), text);
        }
    }

    #[test]
    fn a_setup_link_encodes_and_its_runs_cover_every_dark_module() {
        let uri = "otpauth://totp/OwnCord:ann?secret=JBSWY3DPEHPK3PXP&issuer=OwnCord";
        let code = QrCode::new(uri).unwrap();
        assert_eq!(code.dark.len(), code.side * code.side);
        let drawn: usize = code.runs().iter().map(|(.., len)| len).sum();
        assert_eq!(drawn, code.dark.iter().filter(|d| **d).count());
        // The finder pattern's first row: seven dark modules in a corner.
        assert_eq!(code.runs().first(), Some(&(0, 0, 7)));
        assert!(!format!("{code:?}").contains("true"));
        assert!(QrCode::new(&"x".repeat(8000)).is_none());
    }
}
