//! The Text & images page: what messages show under their text, and taking
//! back the consent for other sites, as the current client's tab
//! (J3vb/OwnCord `Client/src/features/settings/TextImagesTab.ts`). The app
//! follows the switches (`owncord-app`'s `text_images`).

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _, Window, div,
};
use owncord_client::settings::registry;
use owncord_ui::{Button, ButtonKind, Key, Text};

use crate::pages::{Setting, row, section};
use crate::window::SettingsWindow;

const SWITCHES: [Setting; 6] = [
    Setting::noted(
        registry::LINK_PREVIEWS,
        Key::ImagesLinkPreview,
        Key::ImagesLinkPreviewDesc,
    ),
    Setting::noted(registry::EMBEDS, Key::ImagesEmbeds, Key::ImagesEmbedsDesc),
    Setting::noted(
        registry::INLINE_MEDIA,
        Key::ImagesInline,
        Key::ImagesInlineDesc,
    ),
    Setting::noted(
        registry::ANIMATE_GIFS,
        Key::ImagesAnimate,
        Key::ImagesAnimateDesc,
    ),
    Setting::noted(
        registry::SEND_GIFS_AT_ONCE,
        Key::ImagesSendGifs,
        Key::ImagesSendGifsDesc,
    ),
    Setting::noted(
        registry::ANIMATE_EMOJI,
        Key::ImagesAnimateEmoji,
        Key::ImagesAnimateEmojiDesc,
    ),
];

/// Which buttons a message box shows.
const BUTTONS: [Setting; 5] = [
    Setting::noted(
        registry::EMOJI_BUTTON,
        Key::ImagesEmojiButton,
        Key::ImagesEmojiButtonDesc,
    ),
    Setting::noted(
        registry::STICKER_BUTTON,
        Key::ImagesStickerButton,
        Key::ImagesStickerButtonDesc,
    ),
    Setting::noted(
        registry::GIF_BUTTON,
        Key::ImagesGifButton,
        Key::ImagesGifButtonDesc,
    ),
    Setting::noted(
        registry::POLL_BUTTON,
        Key::ImagesPollButton,
        Key::ImagesPollButtonDesc,
    ),
    Setting::noted(
        registry::VOICE_BUTTON,
        Key::ImagesVoiceButton,
        Key::ImagesVoiceButtonDesc,
    ),
];

const RESET: Setting = Setting::noted("", Key::ImagesReset, Key::ImagesResetDesc);

/// The page's rows, for the search.
pub const SETTINGS: &[Setting] = &[
    SWITCHES[0],
    SWITCHES[1],
    SWITCHES[2],
    SWITCHES[3],
    SWITCHES[4],
    SWITCHES[5],
    RESET,
    BUTTONS[0],
    BUTTONS[1],
    BUTTONS[2],
    BUTTONS[3],
    BUTTONS[4],
    crate::trusted_sites::SITES,
];

pub(crate) fn page(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut switches = |of: &[Setting]| -> Vec<AnyElement> {
        of.iter()
            .map(|setting| setting.row(view.switch(setting.key, window, cx), cx))
            .collect()
    };
    let mut rows = switches(&SWITCHES);
    let buttons = switches(&BUTTONS);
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
    rows.push(if view.consent_reset {
        let done = Text::new(Key::ImagesResetDone).resolve();
        row(RESET.label, Some(done), reset, cx)
    } else {
        RESET.row(reset, cx)
    });
    vec![
        section(Key::ImagesMedia, rows, cx),
        section(Key::ImagesChatBar, buttons, cx),
        view.trusted_sites.clone().into_any_element(),
    ]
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
