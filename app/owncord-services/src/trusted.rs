//! The screens' way to the sites whose links open without asking (D-493).

use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::TrustedSites;

#[derive(Default)]
struct Trusted(Arc<TrustedSites>);

impl Global for Trusted {}

/// Uses the client's saved `sites`.
pub fn init_trusted_sites(sites: Arc<TrustedSites>, cx: &mut App) {
    cx.set_global(Trusted(sites));
}

/// The trusted sites. Without [`init_trusted_sites`] they last for this run
/// only.
pub fn trusted_sites(cx: &mut App) -> Arc<TrustedSites> {
    Arc::clone(&cx.default_global::<Trusted>().0)
}
