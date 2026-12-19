//! Consent for content from other sites (UI-21, D-210): each server's
//! choice, kept on its saved profile, and the items the user let load one
//! by one, kept for this run only.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::{ExternalChoice, ProfileStore};
use owncord_viewmodel::embeds::concealed;

/// The consent state. Without [`init_external_content`] choices last for
/// this run only.
#[derive(Default)]
pub struct ExternalContent {
    profiles: Option<Arc<ProfileStore>>,
    /// Choices for servers the profile list does not hold.
    unsaved: HashMap<Arc<str>, ExternalChoice>,
    /// Items admitted one by one, by server key.
    admitted: HashMap<Arc<str>, HashSet<Arc<str>>>,
}

impl Global for ExternalContent {}

/// Keeps each server's choice on its saved profile in `profiles`.
pub fn init_external_content(profiles: Arc<ProfileStore>, cx: &mut App) {
    cx.set_global(ExternalContent {
        profiles: Some(profiles),
        ..ExternalContent::default()
    });
}

impl ExternalContent {
    /// The choice of the server `key`; `None` until the user picks one.
    pub fn choice(key: &str, cx: &App) -> Option<ExternalChoice> {
        let this = cx.try_global::<Self>()?;
        this.profiles
            .as_ref()
            .and_then(|p| p.external_content(key))
            .or_else(|| this.unsaved.get(key).copied())
    }

    /// Whether `url` on the server `key` shows only its Load button.
    pub fn concealed(key: &str, url: &str, cx: &App) -> bool {
        let none = HashSet::new();
        let admitted = cx
            .try_global::<Self>()
            .and_then(|c| c.admitted.get(key))
            .unwrap_or(&none);
        concealed(Self::choice(key, cx), admitted, url)
    }

    /// Lets `url` on the server `key` load, for this run.
    pub fn admit(key: &Arc<str>, url: &Arc<str>, cx: &mut App) {
        cx.default_global::<Self>()
            .admitted
            .entry(Arc::clone(key))
            .or_default()
            .insert(Arc::clone(url));
    }

    /// Sets the server `key`'s choice, on its profile when it has one.
    pub fn choose(key: &Arc<str>, choice: ExternalChoice, cx: &mut App) {
        let this = cx.default_global::<Self>();
        let saved = this
            .profiles
            .as_ref()
            .is_some_and(|p| p.set_external_content(key, Some(choice)).is_ok());
        if saved {
            this.unsaved.remove(key);
        } else {
            this.unsaved.insert(Arc::clone(key), choice);
        }
    }
}
