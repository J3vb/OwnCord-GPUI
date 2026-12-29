// Modified for OwnCord-GPUI: the installed fonts are read beside the rest of the
// start (D-581).

use std::{
    borrow::Cow,
    sync::{Arc, OnceLock},
    thread::JoinHandle,
};

use anyhow::Result;
use gpui::{
    Bounds, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout,
    MissingGlyphSink, Pixels, PlatformTextSystem, RenderGlyphParams, Size, TextRenderingMode,
};
use parking_lot::Mutex;

pub(crate) use gpui_renderer_wgpu::CosmicTextSystem;

/// The text system, made on its own thread because reading the fonts of a full
/// desktop takes a noticeable part of the start. The first call that needs a
/// font waits for it.
pub(crate) struct LateTextSystem {
    ready: OnceLock<CosmicTextSystem>,
    /// `None` once the first call that needs a font came.
    pending: Mutex<Option<Pending>>,
}

struct Pending {
    loading: Loading,
    fonts: Vec<Cow<'static, [u8]>>,
}

enum Loading {
    Thread(JoinHandle<CosmicTextSystem>),
    /// There was no thread to be had: made by the first call that needs it.
    Later(&'static str),
}

impl LateTextSystem {
    pub(crate) fn new(system_font_fallback: &'static str) -> Self {
        let loading = std::thread::Builder::new()
            .name("fonts".into())
            .spawn(move || CosmicTextSystem::new(system_font_fallback))
            .map_or_else(
                |error| {
                    log::warn!("no thread to read the fonts on: {error}");
                    Loading::Later(system_font_fallback)
                },
                Loading::Thread,
            );
        Self {
            ready: OnceLock::new(),
            pending: Mutex::new(Some(Pending {
                loading,
                fonts: Vec::new(),
            })),
        }
    }

    fn get(&self) -> &CosmicTextSystem {
        self.ready.get_or_init(|| {
            let pending = self.pending.lock().take();
            let Some(Pending { loading, fonts }) = pending else {
                unreachable!("only a panic while the fonts were read leaves nothing here");
            };
            let system = match loading {
                Loading::Thread(thread) => thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                Loading::Later(system_font_fallback) => CosmicTextSystem::new(system_font_fallback),
            };
            if !fonts.is_empty()
                && let Err(error) = system.add_fonts(fonts)
            {
                log::error!("the app's own fonts could not be added: {error:#}");
            }
            system
        })
    }
}

impl PlatformTextSystem for LateTextSystem {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> Result<()> {
        if let Some(pending) = self.pending.lock().as_mut() {
            pending.fonts.extend(fonts);
            return Ok(());
        }
        self.get().add_fonts(fonts)
    }

    fn set_missing_glyph_sink(&self, sink: Option<Arc<dyn MissingGlyphSink>>) {
        self.get().set_missing_glyph_sink(sink);
    }

    fn all_font_names(&self) -> Vec<String> {
        self.get().all_font_names()
    }

    fn font_id(&self, font: &Font) -> Result<FontId> {
        self.get().font_id(font)
    }

    fn prewarm_fonts(&self, font_ids: &[FontId]) {
        self.get().prewarm_fonts(font_ids);
    }

    fn font_metrics(&self, font_id: FontId) -> FontMetrics {
        self.get().font_metrics(font_id)
    }

    fn typographic_bounds(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Bounds<f32>> {
        self.get().typographic_bounds(font_id, glyph_id)
    }

    fn advance(&self, font_id: FontId, glyph_id: GlyphId) -> Result<Size<f32>> {
        self.get().advance(font_id, glyph_id)
    }

    fn glyph_for_char(&self, font_id: FontId, ch: char) -> Option<GlyphId> {
        self.get().glyph_for_char(font_id, ch)
    }

    fn glyph_raster_bounds(&self, params: &RenderGlyphParams) -> Result<Bounds<DevicePixels>> {
        self.get().glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        raster_bounds: Bounds<DevicePixels>,
    ) -> Result<(Size<DevicePixels>, Vec<u8>)> {
        self.get().rasterize_glyph(params, raster_bounds)
    }

    fn layout_line(&self, text: &str, font_size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.get().layout_line(text, font_size, runs)
    }

    fn recommended_rendering_mode(&self, font_id: FontId, font_size: Pixels) -> TextRenderingMode {
        self.get().recommended_rendering_mode(font_id, font_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_added_before_and_after_the_first_question_are_there() {
        let system = LateTextSystem::new("IBM Plex Sans");
        system.add_fonts(vec![Cow::Borrowed(FONT)]).unwrap();
        assert!(system.ready.get().is_none(), "adding does not wait");
        let named = |system: &LateTextSystem| {
            system
                .all_font_names()
                .iter()
                .any(|name| name == "GpuiTestColor")
        };
        assert!(named(&system));

        let system = LateTextSystem::new("IBM Plex Sans");
        assert!(!named(&system));
        system.add_fonts(vec![Cow::Borrowed(FONT)]).unwrap();
        assert!(named(&system));
    }

    #[test]
    fn a_font_of_the_app_replaces_an_installed_one_of_the_same_name() {
        // The installed one differs in its units, to tell the two apart.
        let mut installed = INTER.to_vec();
        let head = installed.windows(4).position(|tag| tag == b"head").unwrap();
        let start = u32::from_be_bytes(installed[head + 8..head + 12].try_into().unwrap());
        let units = start as usize + 18;
        installed[units..units + 2].copy_from_slice(&1000_u16.to_be_bytes());

        let system = LateTextSystem::new("IBM Plex Sans");
        system.add_fonts(vec![Cow::Owned(installed)]).unwrap();
        system.add_fonts(vec![Cow::Borrowed(FONT)]).unwrap();
        let units = || {
            let id = system.font_id(&gpui::font("Inter")).unwrap();
            system.font_metrics(id).units_per_em
        };
        assert_eq!(units(), 1000, "another family leaves it alone");
        system.add_fonts(vec![Cow::Borrowed(INTER)]).unwrap();
        assert_eq!(units(), 2048);
    }

    const INTER: &[u8] =
        include_bytes!("../../../../app/owncord-ui/assets/fonts/Inter-Regular.ttf");
    const FONT: &[u8] = include_bytes!("../../../gpui-0.3.0/test_fonts/GpuiTestColor.ttf");
}
