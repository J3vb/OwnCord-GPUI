//! The OwnCord logo: the "OC" monogram in the current client's gradient
//! (J3vb/OwnCord `Client/src/features/connection/ocLogo.ts`, AGPL-3.0),
//! drawn once to `assets/oc-logo.png` by `assets/make-oc-logo.py` because
//! GPUI fills text with one colour only.

use std::sync::{Arc, OnceLock};

use gpui::{App, Image, ImageFormat, IntoElement, RenderOnce, Styled as _, Window, img, px};

static LOGO_PNG: &[u8] = include_bytes!("../assets/oc-logo.png");
/// KLIPY's own mark for pictures, as the current client has it
/// (J3vb/OwnCord `Client/src/assets/KLIPY Light with logo.svg`).
static KLIPY_SVG: &[u8] = include_bytes!("../assets/klipy-light.svg");

/// The mark KLIPY asks for on its GIFs, `height` tall.
#[derive(IntoElement)]
pub struct KlipyMark {
    height: gpui::Pixels,
}

impl KlipyMark {
    /// The mark at `height` (the width follows the picture).
    pub fn new(height: gpui::Pixels) -> Self {
        Self { height }
    }
}

impl RenderOnce for KlipyMark {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        static IMAGE: OnceLock<Arc<Image>> = OnceLock::new();
        let mark = Arc::clone(
            IMAGE.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Svg, KLIPY_SVG.to_vec()))),
        );
        // The picture is 389.2 x 133.2.
        img(mark)
            .h(self.height)
            .w(self.height * (389.2 / 133.2))
            .flex_none()
    }
}

fn logo_image() -> Arc<Image> {
    static IMAGE: OnceLock<Arc<Image>> = OnceLock::new();
    Arc::clone(
        IMAGE.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_PNG.to_vec()))),
    )
}

/// The monogram, `height` tall.
#[derive(IntoElement)]
pub struct OcLogo {
    height: gpui::Pixels,
}

impl OcLogo {
    /// The logo at `height` (the width follows the picture).
    pub fn new(height: gpui::Pixels) -> Self {
        Self { height }
    }
}

impl RenderOnce for OcLogo {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        // The picture is 397 x 220.
        let width = self.height * (397.0 / 220.0);
        img(logo_image())
            .h(self.height)
            .w(width)
            .flex_none()
            .min_w(px(0.))
    }
}
