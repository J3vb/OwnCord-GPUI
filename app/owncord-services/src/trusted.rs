//! The screens' way to what the user trusted: the sites whose links open
//! without asking (D-493), and the servers' certificates (UI-191).

use std::rc::Rc;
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

/// A server whose certificate the user trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedServer {
    /// Its key (TLS-3).
    pub key: Arc<str>,
    /// Its name and address in the server list, while it is in there.
    pub saved: Option<(String, String)>,
    /// The certificate's SHA-256, colon-hex.
    pub fingerprint: String,
}

/// The certificates the user trusts.
pub trait TrustedServers {
    /// All of them: first the servers of the list, in its order.
    fn list(&self) -> Vec<TrustedServer>;
    /// The next connection to the server `key` asks about its certificate;
    /// one that is open ends.
    fn forget(&self, key: &str);
}

struct Certificates(Rc<dyn TrustedServers>);

impl Global for Certificates {}

/// Uses the certificates in `servers`.
pub fn init_trusted_servers(servers: Rc<dyn TrustedServers>, cx: &mut App) {
    cx.set_global(Certificates(servers));
}

/// The certificates the user trusts; `None` before [`init_trusted_servers`].
#[must_use]
pub fn trusted_servers(cx: &App) -> Option<Rc<dyn TrustedServers>> {
    cx.try_global::<Certificates>().map(|c| Rc::clone(&c.0))
}
