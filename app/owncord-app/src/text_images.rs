//! The Text & images settings in effect (D-222): which embeds messages show
//! follows `text_images.*` in the settings store, and so does whether GIFs
//! play by themselves (D-218), what picking one does, and the buttons a
//! message box shows.

use std::sync::Arc;

use gpui::{App, WeakEntity};
use owncord_client::settings::registry;
use owncord_client::{SettingGroup, SettingsStore};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::embeds::EmbedKinds;

/// Does what the switches ask for, now and on every change.
pub fn follow(store: Arc<SettingsStore>, models: WeakEntity<ViewModels>, cx: &mut App) {
    let mut rx = store.subscribe(SettingGroup::TextImages);
    apply(&store, cx);
    cx.spawn(async move |cx| {
        while rx.changed().await.is_ok() {
            cx.update(|cx| {
                apply(&store, cx);
                redraw(&models, cx);
            });
        }
    })
    .detach();
}

fn apply(store: &SettingsStore, cx: &mut App) {
    owncord_services::set_shown_embeds(kinds(store), cx);
    let on = store.group(SettingGroup::TextImages);
    feat_chat::set_animate_gifs(on.bool(registry::ANIMATE_GIFS), cx);
    owncord_services::set_animate_emoji(on.bool(registry::ANIMATE_EMOJI), cx);
    feat_chat::ChatBar {
        emoji: on.bool(registry::EMOJI_BUTTON),
        stickers: on.bool(registry::STICKER_BUTTON),
        gifs: on.bool(registry::GIF_BUTTON),
        polls: on.bool(registry::POLL_BUTTON),
        voice: on.bool(registry::VOICE_BUTTON),
        send_gifs_at_once: on.bool(registry::SEND_GIFS_AT_ONCE),
    }
    .set(cx);
}

/// Forgets what the user let load from other sites, on every server.
pub fn reset_external_content(models: &WeakEntity<ViewModels>, cx: &mut App) {
    owncord_services::ExternalContent::reset_all(cx);
    redraw(models, cx);
}

fn redraw(models: &WeakEntity<ViewModels>, cx: &mut App) {
    drop(models.update(cx, |m, cx| m.redraw_windows(cx)));
}

fn kinds(store: &SettingsStore) -> EmbedKinds {
    let on = store.group(SettingGroup::TextImages);
    EmbedKinds {
        pages: on.bool(registry::LINK_PREVIEWS),
        videos: on.bool(registry::EMBEDS),
        images: on.bool(registry::INLINE_MEDIA),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::Consent;
    use owncord_client::{ExternalChoice, ProfileStore, SettingValue};

    /// A switch turned off hides its embeds and takes the consent back; the
    /// saved state at the start does not.
    #[gpui::test]
    fn the_switches_follow_the_store(cx: &mut gpui::TestAppContext) {
        let store = Arc::new(SettingsStore::new());
        let profiles = Arc::new(ProfileStore::new(None));
        profiles.remember("s", "s", "me", None, 0).unwrap();
        let auto = Some(ExternalChoice::Auto);
        profiles.set_external_content("s", auto).unwrap();
        store
            .set(registry::EMBEDS, SettingValue::Bool(false))
            .unwrap();
        cx.update(|cx| {
            owncord_services::init_external_content(Consent::over(Arc::clone(&profiles)), cx);
            follow(Arc::clone(&store), WeakEntity::new_invalid(), cx);
            assert!(!owncord_services::shown_embeds(cx).videos);
        });
        assert_eq!(profiles.external_content("s"), auto, "nothing changed yet");

        store
            .set(registry::EMBEDS, SettingValue::Bool(true))
            .unwrap();
        cx.run_until_parked();
        assert!(cx.update(|cx| owncord_services::shown_embeds(cx).videos));
        assert_eq!(profiles.external_content("s"), auto, "turning on keeps it");

        store
            .set(registry::INLINE_MEDIA, SettingValue::Bool(false))
            .unwrap();
        cx.run_until_parked();
        assert!(!cx.update(|cx| owncord_services::shown_embeds(cx).images));
        assert_eq!(profiles.external_content("s"), None);
    }
}
