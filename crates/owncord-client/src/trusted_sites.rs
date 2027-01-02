//! The sites whose links open without asking first, saved in
//! `<config>/trusted_sites.json` (D-493). The choice is the user's own and
//! never reaches a server.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/net/trustedDomains.ts`: exact hosts, the newest
//! [`MAX_TRUSTED_SITES`] of them.

use std::sync::Arc;

use owncord_persist::{MAX_TRUSTED_SITE_BYTES, MAX_TRUSTED_SITES, TrustedSitesFile};
use owncord_text::LinkForm;
use owncord_text::link::check_link;

use crate::saved_choices::{ChoicesSink, SavedChoices};

/// The trusted sites.
#[derive(Debug, Default)]
pub struct TrustedSites {
    saved: SavedChoices<TrustedSitesFile>,
}

/// `host` as a site: the form [`check_link`] gives a link's host. `None`
/// for anything but a host.
fn site(host: &str) -> Option<String> {
    let check = check_link(&format!("https://{host}/"), LinkForm::Bare, |_| true)?;
    let whole = check.url.path() == "/"
        && check.url.port().is_none()
        && check.url.query().is_none()
        && check.url.fragment().is_none();
    (whole && !check.confirm && check.host.len() <= MAX_TRUSTED_SITE_BYTES).then_some(check.host)
}

impl TrustedSites {
    /// The sites of `file`; without a sink they last for this run only.
    #[must_use]
    pub fn new(
        file: TrustedSitesFile,
        sink: Option<Arc<dyn ChoicesSink<TrustedSitesFile>>>,
    ) -> Self {
        Self {
            saved: SavedChoices::new(file, sink),
        }
    }

    /// Whether links to `host` open without asking.
    #[must_use]
    pub fn trusts(&self, host: &str) -> bool {
        self.saved.read().sites.iter().any(|s| s == host)
    }

    /// The trusted sites, by name.
    #[must_use]
    pub fn list(&self) -> Vec<Arc<str>> {
        let mut out: Vec<Arc<str>> = self
            .saved
            .read()
            .sites
            .iter()
            .map(|s| Arc::from(s.as_str()))
            .collect();
        out.sort();
        out
    }

    /// Trusts `host` from now on. Past the cap the one trusted longest ago
    /// goes.
    pub fn trust(&self, host: &str) {
        let Some(site) = site(host) else {
            return;
        };
        self.saved.change(true, |f| {
            f.sites.retain(|s| *s != site);
            f.sites.push(site);
            let over = f.sites.len().saturating_sub(MAX_TRUSTED_SITES);
            f.sites.drain(..over);
        });
    }

    /// Asks again before a link to `host` opens.
    pub fn forget(&self, host: &str) {
        self.saved.change(true, |f| f.sites.retain(|s| s != host));
    }

    /// Takes over the sites `from` that are not here yet, as trusted before
    /// every one that is. Returns how many were taken.
    pub fn import(&self, from: &[String]) -> usize {
        let taken = self.saved.change(true, |f| {
            let room = MAX_TRUSTED_SITES.saturating_sub(f.sites.len());
            let mut new: Vec<String> = from
                .iter()
                .filter(|s| !f.sites.contains(s))
                .rev()
                .take(room)
                .cloned()
                .collect();
            new.reverse();
            let taken = new.len();
            f.sites.splice(0..0, new);
            taken
        });
        taken.unwrap_or_default()
    }
}

/// The sites the current client saved (`owncord:trustedLinkDomains`, a JSON
/// list), without what is no host.
#[must_use]
pub fn from_current_client(raw: Option<&str>) -> Vec<String> {
    let saved: Vec<serde_json::Value> = raw
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    for site in saved.iter().filter_map(|v| site(v.as_str()?)) {
        if !out.contains(&site) {
            out.push(site);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_trusted_by_its_exact_host() {
        let sites = TrustedSites::default();
        sites.trust("GitHub.com.");
        assert!(sites.trusts("github.com"));
        assert!(!sites.trusts("gist.github.com") && !sites.trusts("github.com.evil.example"));
        for bad in [
            "",
            "a b",
            "me@github.com",
            "github.com/x",
            "github.com:8443",
        ] {
            sites.trust(bad);
        }
        assert_eq!(sites.list(), [Arc::from("github.com")]);
        sites.forget("github.com");
        assert!(sites.list().is_empty());
    }

    /// Edge case: at the cap the site trusted longest ago goes, and an
    /// import never pushes out one the user trusted here.
    #[test]
    fn the_newest_sites_are_kept() {
        let sites = TrustedSites::default();
        for n in 0..=MAX_TRUSTED_SITES {
            sites.trust(&format!("s{n}.example"));
        }
        assert_eq!(sites.list().len(), MAX_TRUSTED_SITES);
        assert!(!sites.trusts("s0.example") && sites.trusts("s1.example"));
        assert_eq!(sites.import(&["old.example".into()]), 0);

        sites.forget("s1.example");
        let old = from_current_client(Some(r#"["one.example", 7, "a/b", "Two.example"]"#));
        assert_eq!(old, ["one.example", "two.example"]);
        assert_eq!(sites.import(&old), 1);
        assert!(sites.trusts("two.example"), "the newest of them");
    }
}
