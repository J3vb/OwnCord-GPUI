//! The views' way to the client's consent for content from other sites
//! (UI-21, D-210), and the embed kinds the user wants to see.

use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::{Consent, ExternalChoice};
use owncord_viewmodel::embeds::EmbedKinds;

/// The client's consent state. Without [`init_external_content`] choices
/// last for this run only.
#[derive(Default)]
pub struct ExternalContent {
    consent: Arc<Consent>,
}

impl Global for ExternalContent {}

struct ShownEmbeds(EmbedKinds);

impl Global for ShownEmbeds {}

/// The kinds of embed messages show; all of them until set.
pub fn shown_embeds(cx: &App) -> EmbedKinds {
    cx.try_global::<ShownEmbeds>()
        .map_or_else(EmbedKinds::default, |s| s.0)
}

/// Sets the kinds of embed messages show. Turning one off takes the consent
/// for other sites back as well, as the current client does: turned on
/// again, it asks again. The first call is the saved state at the start and
/// takes nothing back. The caller redraws the messages.
pub fn set_shown_embeds(kinds: EmbedKinds, cx: &mut App) {
    let before = cx.try_global::<ShownEmbeds>().map(|s| s.0);
    cx.set_global(ShownEmbeds(kinds));
    if before.is_some_and(|b| kinds.hides_more_than(b)) {
        ExternalContent::reset_all(cx);
    }
}

/// Uses the client's `consent`, which its media fetches check.
pub fn init_external_content(consent: Arc<Consent>, cx: &mut App) {
    cx.set_global(ExternalContent { consent });
}

impl ExternalContent {
    /// The choice of the server `key`; `None` until the user picks one.
    pub fn choice(key: &str, cx: &App) -> Option<ExternalChoice> {
        cx.try_global::<Self>()?.consent.choice(key)
    }

    /// Whether `url` on the server `key` shows only its Load button.
    pub fn concealed(key: &str, url: &str, cx: &App) -> bool {
        !cx.try_global::<Self>()
            .is_some_and(|c| c.consent.allowed(key, url))
    }

    /// Lets `url` on the server `key` load, for this run.
    pub fn admit(key: &str, url: &str, cx: &mut App) {
        cx.default_global::<Self>().consent.admit(key, url);
    }

    /// Forgets every server's choice and every item let through, so each
    /// asks again, drops what was fetched from other sites, and closes a
    /// video that plays. The caller tells the message lists, which measure
    /// their rows again.
    pub fn reset_all(cx: &mut App) {
        cx.default_global::<Self>().consent.reset();
        crate::YouTube::close(cx);
        crate::Pictures::forget_external(cx);
        cx.refresh_windows();
    }

    /// Sets the server `key`'s choice, on its profile when it has one.
    /// People's pictures follow it anywhere, so everything is drawn again.
    pub fn choose(key: &str, choice: ExternalChoice, cx: &mut App) {
        cx.default_global::<Self>().consent.choose(key, choice);
        cx.refresh_windows();
    }
}
