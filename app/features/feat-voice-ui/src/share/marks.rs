//! What the two cards of a running share have in common: the one behind the
//! button (UI-157) and the one over the picture (UI-240).

use gpui::{App, ParentElement as _, SharedString, Styled as _, div, px};
use owncord_client::types::{ScreenSource, SoundShareState};
use owncord_ui::{Key, Theme};

use super::{ScreenShares, words};

/// A chip; a `good` one is green.
pub(crate) fn pill(text: SharedString, good: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .px(t.space.s2)
        .py(px(3.))
        .rounded_full()
        .bg(c.bg_input)
        .border_1()
        .border_color(if good {
            c.text_positive.opacity(0.45)
        } else {
            c.border
        })
        .text_size(t.text.xxs)
        .text_color(if good { c.text_positive } else { c.text_normal })
        .child(text)
}

/// LIVE, a red pill with a white dot.
pub(crate) fn live_pill(cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(6.))
        .py(px(2.))
        .rounded(t.radius.sm)
        .bg(t.colors.danger_fill)
        .text_size(t.text.xxs)
        .font_weight(gpui::FontWeight::EXTRA_BOLD)
        .text_color(t.colors.on_fill)
        .child(div().size(px(6.)).rounded_full().bg(t.colors.on_fill))
        .child(words(Key::Live))
}

/// "You're sharing a window".
pub(super) fn sharing(source: ScreenSource) -> SharedString {
    words(match source {
        ScreenSource::Screen { .. } => Key::ShareCardScreen,
        ScreenSource::Desktop { .. } => Key::ShareCardAny,
        _ => Key::ShareCardWindow,
    })
}

/// What the user shares, in words, and its name where that is known.
pub(crate) fn what_text(shares: &ScreenShares) -> (SharedString, SharedString) {
    match &shares.shared {
        Some(shared) => (sharing(shared.share.source), shared.name.clone()),
        None => (words(Key::ShareCardAny), SharedString::default()),
    }
}

/// Whether the sound goes along, in words, and whether it does.
pub(crate) fn sound_words(sound: SoundShareState) -> (SharedString, bool) {
    let key = match sound {
        SoundShareState::On => Key::ShareSoundOn,
        SoundShareState::Starting => Key::ShareSoundStarting,
        _ => Key::ShareSoundOff,
    };
    (words(key), sound == SoundShareState::On)
}
