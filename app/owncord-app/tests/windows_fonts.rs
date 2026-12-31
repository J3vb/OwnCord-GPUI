//! The fonts of Windows as the app draws with them (D-714), through the real
//! text system of Windows.
#![cfg(windows)]

use std::sync::Arc;

use gpui::{Font, FontWeight, Platform as _, TextRun, TextSystem, WindowTextSystem, black, px};
use gpui_platform_windows::WindowsPlatform;
use owncord_viewmodel::EmojiCatalog;

fn text_system(platform: &WindowsPlatform) -> Arc<TextSystem> {
    Arc::new(TextSystem::new(platform.text_system()))
}

/// Whether every sign of `text` is drawn in colour in `family`.
fn in_colour(text: &str, family: &str, weight: FontWeight, windows: &WindowTextSystem) -> bool {
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: family.to_owned().into(),
            weight,
            ..Font::default()
        },
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = windows.layout_line(text, px(16.), &[run], None);
    let mut glyphs = line.runs.iter().flat_map(|r| &r.glyphs).peekable();
    glyphs.peek().is_some() && glyphs.all(|g| g.is_emoji)
}

#[test]
fn windows_has_a_family_for_text_and_one_for_code() {
    let names = text_system(&WindowsPlatform::new(false).unwrap()).all_font_names();
    let has = |wanted: &str| names.iter().any(|n| n == wanted);
    assert!(has("Segoe UI"), "{names:?}");
    assert!(has("Consolas"), "{names:?}");
}

/// The family of the text comes before the emoji font, and Segoe UI has a few
/// signs that people read as emoji.
#[test]
fn emoji_keep_their_colour_in_the_fonts_of_windows() {
    let fonts = text_system(&WindowsPlatform::new(false).unwrap());
    let windows = WindowTextSystem::new(Arc::clone(&fonts));
    let mut lost = Vec::new();
    for family in ["Segoe UI Variable Text", "Segoe UI", "Consolas"] {
        if !fonts.all_font_names().iter().any(|n| n == family) {
            continue;
        }
        for weight in [FontWeight::NORMAL, FontWeight::BOLD] {
            for (_, group) in EmojiCatalog::get().groups() {
                for emoji in group {
                    // An older Windows has no colours for the newest ones.
                    if in_colour(emoji.ch, "Segoe UI Emoji", weight, &windows)
                        && !in_colour(emoji.ch, family, weight, &windows)
                    {
                        lost.push((family, weight.0, emoji.ch));
                    }
                }
            }
        }
    }
    assert!(lost.is_empty(), "{} without colour: {lost:?}", lost.len());
}
