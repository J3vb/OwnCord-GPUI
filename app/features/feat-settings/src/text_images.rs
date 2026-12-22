//! The Text & images page: what messages show under their text, and taking
//! back the consent for other sites, as the current client's tab
//! (J3vb/OwnCord `Client/src/features/settings/TextImagesTab.ts`). The app
//! follows the switches (`owncord-app`'s `text_images`).

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Window, div,
};
use owncord_client::settings::registry;
use owncord_ui::{Button, ButtonKind, Key, Text};

use crate::pages::{row, section};
use crate::window::SettingsWindow;

/// The page's settings, for the search.
pub const SETTINGS: &[(&str, Key)] = &[
    (registry::LINK_PREVIEWS, Key::ImagesLinkPreview),
    (registry::EMBEDS, Key::ImagesEmbeds),
    (registry::INLINE_MEDIA, Key::ImagesInline),
    (registry::ANIMATE_GIFS, Key::ImagesAnimate),
    ("", Key::ImagesReset),
];

const NOTES: [Key; 4] = [
    Key::ImagesLinkPreviewDesc,
    Key::ImagesEmbedsDesc,
    Key::ImagesInlineDesc,
    Key::ImagesAnimateDesc,
];

pub(crate) fn page(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut rows: Vec<AnyElement> = SETTINGS
        .iter()
        .zip(NOTES)
        .map(|(&(key, label), note)| {
            let control = view.switch(key, window, cx);
            row(label, Some(Text::new(note).resolve()), control, cx)
        })
        .collect();
    let note = if view.consent_reset {
        Key::ImagesResetDone
    } else {
        Key::ImagesResetDesc
    };
    let me = cx.entity().downgrade();
    let reset = div()
        .debug_selector(|| "settings-reset-consent".into())
        .child(
            Button::new(
                "settings-reset-consent",
                ButtonKind::Secondary,
                Text::new(Key::ImagesResetButton),
            )
            .small()
            .on_click(move |_, cx| {
                me.update(cx, SettingsWindow::reset_consent).ok();
            }),
        )
        .into_any_element();
    rows.push(row(
        Key::ImagesReset,
        Some(Text::new(note).resolve()),
        reset,
        cx,
    ));
    vec![section(Key::ImagesMedia, rows, cx)]
}

impl SettingsWindow {
    /// Makes every server ask again before content from other sites loads,
    /// and says so until the window closes.
    pub fn reset_consent(&mut self, cx: &mut Context<Self>) {
        self.actions.reset_external_content(cx);
        self.consent_reset = true;
        cx.notify();
    }
}
