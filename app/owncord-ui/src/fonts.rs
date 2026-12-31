//! The two font families of the app (UI-05, D-714): on Windows those of the
//! system, as in the current client, elsewhere and as a stand-in the bundled
//! ones. `assets/make-fonts.py` made those files. Characters neither family
//! has (emoji, Chinese, Japanese, Arabic) come from the system's other fonts
//! (O-09).

use std::borrow::Cow;
use std::sync::OnceLock;

use gpui::App;

/// The families that come with the app.
const BUNDLED: Families = Families {
    ui: "Inter",
    mono: "JetBrains Mono",
};

/// The families of Windows, the best first. After J3vb/OwnCord (AGPL-3.0)
/// `Client/src/styles/tokens.css`; Cascadia Mono is Cascadia Code without the
/// swaps of typed characters (D-539).
const WINDOWS_UI: [&str; 2] = ["Segoe UI Variable Text", "Segoe UI"];
const WINDOWS_MONO: [&str; 2] = ["Cascadia Mono", "Consolas"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Families {
    ui: &'static str,
    mono: &'static str,
}

/// What this PC draws with, chosen once at the start.
static CHOSEN: OnceLock<Families> = OnceLock::new();

/// The family of all normal text.
pub fn ui_font() -> &'static str {
    CHOSEN.get().unwrap_or(&BUNDLED).ui
}

/// The family of code, codes and fingerprints.
pub fn mono_font() -> &'static str {
    CHOSEN.get().unwrap_or(&BUNDLED).mono
}

/// The families of Windows as far as this PC has them, by its `installed`
/// fonts.
fn windows_families(installed: &[String]) -> Families {
    let first = |wanted: [&'static str; 2], bundled| {
        let has = |name: &&str| installed.iter().any(|i| i == name);
        wanted.into_iter().find(has).unwrap_or(bundled)
    };
    Families {
        ui: first(WINDOWS_UI, BUNDLED.ui),
        mono: first(WINDOWS_MONO, BUNDLED.mono),
    }
}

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

/// Hands the fonts to the text system and chooses the families. Without the
/// files GPUI picks a system font, so a failure costs the look and not the
/// text. On Linux nothing is asked: the first question there waits until the
/// installed fonts are read (D-581).
pub(crate) fn install(cx: &App) {
    let files = FILES.iter().map(|file| Cow::Borrowed(*file)).collect();
    if let Err(err) = cx.text_system().add_fonts(files) {
        tracing::warn!(%err, "the bundled fonts could not be loaded");
    }
    if cfg!(windows) {
        CHOSEN.get_or_init(|| windows_families(&cx.text_system().all_font_names()));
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
    fn the_kit_draws_with_the_chosen_families(cx: &mut gpui::TestAppContext) {
        crate::testing::init(cx);
        cx.update(|cx| {
            let kit = crate::kit::families(cx);
            assert_eq!(kit, [ui_font(), mono_font()]);
        });
    }

    #[cfg(not(windows))]
    #[gpui::test]
    fn only_windows_draws_with_fonts_of_the_system(cx: &mut gpui::TestAppContext) {
        crate::testing::init(cx);
        assert_eq!([ui_font(), mono_font()], [BUNDLED.ui, BUNDLED.mono]);
    }

    #[test]
    fn windows_takes_the_first_family_the_pc_has() {
        let chosen = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(ToString::to_string).collect();
            let f = windows_families(&names);
            [f.ui, f.mono]
        };
        let eleven = [
            "Consolas",
            "Segoe UI",
            "Cascadia Mono",
            "Segoe UI Variable Text",
        ];
        assert_eq!(chosen(&eleven), ["Segoe UI Variable Text", "Cascadia Mono"]);
        let ten = ["Consolas", "Segoe UI", "Segoe UI Emoji"];
        assert_eq!(chosen(&ten), ["Segoe UI", "Consolas"]);
        assert_eq!(chosen(&["Arial"]), [BUNDLED.ui, BUNDLED.mono]);
    }
}
