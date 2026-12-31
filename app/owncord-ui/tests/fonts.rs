//! When the start asks for a font. On Linux the first question waits until
//! the installed fonts are read (D-581). Windows is asked once for the names
//! of its fonts, to choose among them (D-714).

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    Pixels, PlatformTextSystem, RenderGlyphParams, Size, TestAppContext, TestDispatcher,
    TextRenderingMode,
};

/// Counts the fonts that are looked up.
struct Counting {
    stub: NoopTextSystem,
    asked: Arc<AtomicUsize>,
}

impl PlatformTextSystem for Counting {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        self.stub.add_fonts(fonts)
    }
    fn all_font_names(&self) -> Vec<String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.stub.all_font_names()
    }
    fn font_id(&self, font: &Font) -> gpui::Result<FontId> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.stub.font_id(font)
    }
    fn font_metrics(&self, font: FontId) -> FontMetrics {
        self.stub.font_metrics(font)
    }
    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> gpui::Result<Bounds<f32>> {
        self.stub.typographic_bounds(font, glyph)
    }
    fn advance(&self, font: FontId, glyph: GlyphId) -> gpui::Result<Size<f32>> {
        self.stub.advance(font, glyph)
    }
    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        self.stub.glyph_for_char(font, ch)
    }
    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> gpui::Result<Bounds<DevicePixels>> {
        self.stub.glyph_raster_bounds(params)
    }
    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        self.stub.rasterize_glyph(params, bounds)
    }
    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.stub.layout_line(text, size, runs)
    }
    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        self.stub.recommended_rendering_mode(font, size)
    }
}

#[test]
fn the_kit_looks_for_a_font_only_on_windows() {
    let asked = Arc::new(AtomicUsize::new(0));
    let fonts = Counting {
        stub: NoopTextSystem::new(),
        asked: Arc::clone(&asked),
    };
    let cx = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, Arc::new(fonts));
    cx.update(owncord_ui::init);
    cx.run_until_parked();
    let expected = usize::from(cfg!(windows));
    assert_eq!(asked.load(Ordering::SeqCst), expected);
}
