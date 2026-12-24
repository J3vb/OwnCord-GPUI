//! What a message body hands to the glyph painter: with which colours, and
//! which colour glyphs (the emoji of the system font). The text system is a
//! stand-in that writes down what it is asked for.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui::{
    AppContext as _, Bounds, Context, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId,
    Hsla, IntoElement, LineLayout, NoopTextSystem, ParentElement as _, Pixels, PlatformTextSystem,
    Render, RenderGlyphParams, Result, Size, Styled as _, TestAppContext, TestDispatcher,
    TextRenderingMode, Window, div, px, size,
};
use owncord_client::types::Mentions;
use owncord_ui::{NoResolve, RichTextView};

/// The stand-in: [`NoopTextSystem`], where a letter of a right-to-left script
/// puts the line in visual order as the real shapers do.
struct Watching {
    colors: Mutex<Vec<Hsla>>,
    emoji: Mutex<usize>,
}

impl Watching {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            colors: Mutex::default(),
            emoji: Mutex::default(),
        })
    }
}

impl PlatformTextSystem for Watching {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }
    fn font_id(&self, font: &Font) -> Result<FontId> {
        NoopTextSystem.font_id(font)
    }
    fn font_metrics(&self, font: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(font)
    }
    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }
    fn advance(&self, font: FontId, glyph: GlyphId) -> Result<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }
    fn glyph_for_char(&self, font: FontId, c: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, c)
    }
    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        *self.emoji.lock().unwrap() += usize::from(params.is_emoji);
        NoopTextSystem.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        let mut line = NoopTextSystem.layout_line(text, size, runs);
        if text.contains(|c| ('\u{590}'..'\u{600}').contains(&c)) {
            for run in &mut line.runs {
                let mut glyphs: Vec<gpui::ShapedGlyph> = run.glyphs.iter().cloned().collect();
                let places: Vec<_> = glyphs.iter().map(|g| g.position).collect();
                glyphs.reverse();
                for (glyph, place) in glyphs.iter_mut().zip(places) {
                    glyph.position = place;
                }
                run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
            }
        }
        line
    }
    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
    fn glyph_dilation_for_color(&self, color: Hsla) -> u8 {
        self.colors.lock().unwrap().push(color);
        0
    }
}

struct Body {
    markup: &'static str,
    open: bool,
}

impl Render for Body {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let rich = owncord_text::parse(self.markup);
        let open: HashSet<u32> = if self.open {
            (0..8).collect()
        } else {
            HashSet::new()
        };
        div().w(px(480.)).child(
            RichTextView::new("body", &rich, &Mentions::default(), &NoResolve)
                .revealed(Rc::new(open)),
        )
    }
}

/// How many letters of `markup` are drawn in a colour and how many in none,
/// and how many colour glyphs are drawn.
fn drawn(markup: &'static str, open: bool) -> (usize, usize, usize) {
    let seen = Watching::new();
    let mut cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, seen.clone());
    owncord_ui::testing::init(&mut cx);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(&mut cx, size(px(520.), px(400.)), |_, cx| {
            cx.new(|_| Body { markup, open })
        });
    vcx.run_until_parked();
    // One more frame, of its own.
    seen.colors.lock().unwrap().clear();
    vcx.update(|window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let colors = std::mem::take(&mut *seen.colors.lock().unwrap());
    let clear = colors.iter().filter(|c| c.is_transparent()).count();
    let emoji = *seen.emoji.lock().unwrap();
    cx.quit();
    (colors.len() - clear, clear, emoji)
}

/// A closed spoiler has no colour, and an emoji in it is not drawn either.
#[test]
fn a_closed_spoiler_draws_no_emoji() {
    assert_eq!(drawn("a \u{1f370}", false), (2, 0, 1));
    assert_eq!(drawn("a ||b \u{1f370}||", false), (2, 2, 0));
    assert_eq!(drawn("a ||b \u{1f370}||", true), (4, 0, 1));
}

/// In a right-to-left line too, each word has the look of its own part:
/// what stands beside a closed spoiler shows, and the spoiler does not.
#[test]
fn a_right_to_left_line_keeps_each_part_its_look() {
    // "secret" and "peace", three and four letters.
    let (secret, peace) = ("\u{5e1}\u{5d5}\u{5d3}", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    let (first, last) = (
        &*format!("||{secret}|| {peace}").leak(),
        &*format!("{peace} ||{secret}||").leak(),
    );
    for markup in [first, last] {
        assert_eq!(drawn(markup, false), (5, 3, 0), "{markup}");
        assert_eq!(drawn(markup, true), (8, 0, 0), "{markup}");
    }
}
