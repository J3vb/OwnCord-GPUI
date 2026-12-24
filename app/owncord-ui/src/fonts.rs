//! The two bundled font families (UI-05), so the app looks the same on every
//! PC. `assets/make-fonts.py` made the files. Characters neither family has
//! (emoji, Chinese, Japanese, Arabic) come from the system's fonts (O-09).

use std::borrow::Cow;

use gpui::App;

/// The family of all normal text.
pub const UI_FONT: &str = "Inter";
/// The family of code, codes and fingerprints.
pub const MONO_FONT: &str = "JetBrains Mono";

macro_rules! font {
    ($file:literal) => {
        include_bytes!(concat!("../assets/fonts/", $file)).as_slice()
    };
}

const FILES: [&[u8]; 10] = [
    font!("Inter-Regular.ttf"),
    font!("Inter-Medium.ttf"),
    font!("Inter-SemiBold.ttf"),
    font!("Inter-Bold.ttf"),
    font!("Inter-Italic.ttf"),
    font!("Inter-BoldItalic.ttf"),
    font!("JetBrainsMono-Regular.ttf"),
    font!("JetBrainsMono-Bold.ttf"),
    font!("JetBrainsMono-Italic.ttf"),
    font!("JetBrainsMono-BoldItalic.ttf"),
];

/// Hands the fonts to the text system. Without them GPUI picks a system
/// font, so a failure costs the look and not the text.
pub(crate) fn install(cx: &App) {
    let files = FILES.iter().map(|file| Cow::Borrowed(*file)).collect();
    if let Err(err) = cx.text_system().add_fonts(files) {
        tracing::warn!(%err, "the bundled fonts could not be loaded");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_file_is_a_font() {
        for file in FILES {
            assert_eq!(&file[..4], [0, 1, 0, 0], "TrueType outlines");
        }
    }

    #[gpui::test]
    fn the_kit_draws_with_the_bundled_families(cx: &mut gpui::TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            let kit = crate::kit::families(cx);
            assert_eq!(kit, [UI_FONT, MONO_FONT]);
        });
    }
}
