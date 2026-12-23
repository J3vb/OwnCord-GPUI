//! The address of a server's admin panel, which opens in the browser.
//! Ported from J3vb/OwnCord `Client/src/lib/adminPanel.ts` (AGPL-3.0).

use owncord_transport::{AddrPolicy, ServerAddr};

/// A part of the admin panel to open at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdminSection {
    /// The audit log.
    Audit,
    /// The members, with the newest accounts.
    Members,
}

/// The admin panel of the server `key` (a server key: host and port), at
/// `section` when given. `None` for a key that is no address. Always
/// `https`: the browser judges the certificate itself.
#[must_use]
pub fn admin_panel_url(key: &str, section: Option<AdminSection>) -> Option<String> {
    let server = ServerAddr::parse_typed(key, AddrPolicy::default()).ok()?;
    let mut url = server.resolve("/admin").ok()?;
    url.set_fragment(section.map(|s| match s {
        AdminSection::Audit => "audit",
        AdminSection::Members => "users",
    }));
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_is_on_the_servers_own_address() {
        let audit = Some(AdminSection::Audit);
        for (key, section, url) in [
            ("chat.example", None, "https://chat.example/admin"),
            (
                "chat.example:8443",
                audit,
                "https://chat.example:8443/admin#audit",
            ),
            (
                "chat.example",
                Some(AdminSection::Members),
                "https://chat.example/admin#users",
            ),
            // A key keeps an IPv6 address without brackets.
            ("::1", audit, "https://[::1]/admin#audit"),
            ("[::1]:8443", None, "https://[::1]:8443/admin"),
        ] {
            assert_eq!(admin_panel_url(key, section).as_deref(), Some(url));
        }
        for key in ["", "chat example", "a@chat.example"] {
            assert_eq!(admin_panel_url(key, audit), None, "{key}");
        }
    }
}
