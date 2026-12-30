//! The mark of a call whose media is encrypted, in the voice panel and the
//! panel of a direct call.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/securedBadge.ts`
//! and `Client/src/styles/app/voice-widget.css` (`.vw-secured`).

use gpui::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::voice::secured_text;
use owncord_ui::{Text, Theme};

/// The green "Secured", or an amber mark that counts the people whose sound
/// does not decrypt.
pub(in crate::views) fn secured_chip(
    id: &'static str,
    not_decrypted: usize,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    let c = t.colors;
    let (glyph, ground, ink) = match not_decrypted {
        0 => (
            IconName::ShieldCheck,
            c.green.opacity(0.08),
            c.text_positive,
        ),
        _ => (
            IconName::ShieldAlert,
            c.yellow.opacity(0.14),
            c.text_warning,
        ),
    };
    let (word, says) = secured_text(not_decrypted);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex_none()
        .flex()
        .items_center()
        .gap(px(3.))
        .px(px(6.))
        .py(px(1.))
        .rounded_full()
        .bg(ground)
        .text_size(t.text.xxs)
        .line_height(relative(1.2))
        .font_weight(FontWeight::BOLD)
        .text_color(ink)
        .child(icon(glyph).size(px(12.)))
        .child(word.resolve().to_uppercase())
        .tooltip(tooltip(Text::new(says).resolve()))
}
