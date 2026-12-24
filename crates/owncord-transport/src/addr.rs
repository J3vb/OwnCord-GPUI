//! Server addresses (NET-1, NET-2) and the pin-store key (TLS-3).

use std::fmt;
use std::net::Ipv6Addr;

use url::{Host, Url};

use crate::error::TransportError;

/// Longest address accepted, in bytes.
const MAX_ADDR_BYTES: usize = 512;

/// The TLS-3 host key: the shared `owncord-parse` normalisation of host and
/// port (lowercase punycode, default port dropped, IPv6 unbracketed).
/// Persistence and secrets are keyed by it (section 4.2).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ServerKey(String);

impl ServerKey {
    #[cfg(feature = "test-support")]
    pub(crate) fn for_test_support(key: &str) -> Self {
        Self(key.to_owned())
    }

    /// A key already normalised by `owncord_parse::pins`.
    pub(crate) fn from_store_key(key: String) -> Self {
        Self(key)
    }

    /// The key as stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ServerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ServerKey").field(&self.0).finish()
    }
}

impl fmt::Display for ServerKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Address parsing options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AddrPolicy {
    /// Tests only (NET-2): allow `http://` to a loopback IP literal. Such an
    /// address has the same [`ServerKey`] as its `https://` twin.
    pub allow_plain_loopback: bool,
}

/// Why an address was refused (NET-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AddrError {
    /// Empty input.
    #[error("the address is empty")]
    Empty,
    /// Whitespace or control characters, or longer than 512 bytes.
    #[error("the address contains spaces or control characters")]
    BadCharacters,
    /// `user@` or `user:pass@` before the host.
    #[error("the address must not contain a user name")]
    Userinfo,
    /// A scheme other than `https` (or `http` under NET-2).
    #[error("only https addresses are supported")]
    Scheme,
    /// A path other than `/`, a query or a fragment.
    #[error("the address must not contain a path")]
    Path,
    /// `http://` without the developer setting, or not to a loopback IP.
    #[error("plain http is only allowed to a loopback address in developer mode")]
    PlainHttp,
    /// Not parseable as a host with an optional port.
    #[error("not a valid server address")]
    Invalid,
}

/// A validated server address: an origin with path `/`.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerAddr {
    base: Url,
    key: ServerKey,
}

impl fmt::Debug for ServerAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ServerAddr")
            .field(&self.base.as_str())
            .finish()
    }
}

impl ServerAddr {
    /// Parses `host`, `host:port` or `https://host[:port][/]` (NET-1).
    ///
    /// # Errors
    ///
    /// An [`AddrError`] naming the first rule the input breaks.
    pub fn parse(input: &str, policy: AddrPolicy) -> Result<Self, AddrError> {
        if input.is_empty() {
            return Err(AddrError::Empty);
        }
        if input.len() > MAX_ADDR_BYTES
            || input.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(AddrError::BadCharacters);
        }
        let with_scheme = if input.contains("://") {
            input.to_owned()
        } else {
            format!("https://{input}")
        };
        let url = Url::parse(&with_scheme).map_err(|_| AddrError::Invalid)?;
        match url.scheme() {
            "https" => {}
            "http" => {
                if !(policy.allow_plain_loopback && is_loopback_ip(&url)) {
                    return Err(AddrError::PlainHttp);
                }
            }
            _ => return Err(AddrError::Scheme),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(AddrError::Userinfo);
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(AddrError::Path);
        }
        if url.port() == Some(0) {
            return Err(AddrError::Invalid);
        }
        let key = owncord_parse::pins::url_cert_store_key(&url)
            .filter(|k| !k.is_empty())
            .ok_or(AddrError::Invalid)?;
        Ok(Self {
            base: url,
            key: ServerKey(key),
        })
    }

    /// Parses what a user typed or pasted (see [`typed_address`]).
    ///
    /// # Errors
    ///
    /// As [`ServerAddr::parse`].
    pub fn parse_typed(input: &str, policy: AddrPolicy) -> Result<Self, AddrError> {
        Self::parse(&typed_address(input, policy)?, policy)
    }

    /// The pin and secrets key (TLS-3).
    #[must_use]
    pub fn key(&self) -> &ServerKey {
        &self.key
    }

    /// `false` only for a NET-2 plain-http loopback server, which the UI
    /// marks unencrypted.
    #[must_use]
    pub fn is_tls(&self) -> bool {
        self.base.scheme() == "https"
    }

    /// The origin URL, `https://host[:port]/`.
    #[must_use]
    pub fn origin(&self) -> &Url {
        &self.base
    }

    /// The host as a string (punycode, IPv6 without brackets).
    #[must_use]
    pub fn host(&self) -> String {
        match self.base.host() {
            Some(Host::Ipv6(ip)) => ip.to_string(),
            Some(h) => h.to_string(),
            None => String::new(),
        }
    }

    /// The port in use (explicit or the scheme default).
    #[must_use]
    pub fn port(&self) -> u16 {
        self.base.port_or_known_default().unwrap_or(443)
    }

    /// Resolves a server-relative reference such as `/api/v1/files/7` against
    /// the origin (TLS-8). Absolute and scheme-relative URLs, backslashes,
    /// and anything that resolves to another origin are refused.
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`].
    pub fn resolve(&self, reference: &str) -> Result<Url, TransportError> {
        let shaped = reference.starts_with('/')
            && !reference.starts_with("//")
            && !reference.contains('\\')
            && reference.len() <= 2048
            && !reference
                .chars()
                .any(|c| c.is_whitespace() || c.is_control());
        if !shaped {
            return Err(TransportError::ForeignOrigin);
        }
        let url = self
            .base
            .join(reference)
            .map_err(|_| TransportError::ForeignOrigin)?;
        if url.origin() != self.base.origin() || !url.username().is_empty() {
            return Err(TransportError::ForeignOrigin);
        }
        Ok(url)
    }

    /// `wss://host[:port]/api/v1/ws` (or `ws://` under NET-2).
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`] if the URL cannot be built.
    pub fn ws_url(&self) -> Result<Url, TransportError> {
        let mut url = self.resolve("/api/v1/ws")?;
        let scheme = if self.is_tls() { "wss" } else { "ws" };
        url.set_scheme(scheme)
            .map_err(|()| TransportError::ForeignOrigin)?;
        Ok(url)
    }
}

/// The server a user typed or pasted, as an address to keep: spaces around
/// it, `https://`, `http://` (the connection is `https` all the same, except
/// under NET-2) and a link's path go, and an IPv6 address without brackets
/// gets them.
///
/// # Errors
///
/// As [`ServerAddr::parse`].
pub fn typed_address(input: &str, policy: AddrPolicy) -> Result<String, AddrError> {
    let input = input.trim();
    let (scheme, rest) = input.split_once("://").unwrap_or(("https", input));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() {
        return Err(AddrError::Empty);
    }
    let bare = authority.trim_end_matches(':');
    if ["http", "https"]
        .iter()
        .any(|s| bare.eq_ignore_ascii_case(s))
    {
        // "https:/host", "https//host": the scheme mistyped, not a server.
        return Err(AddrError::Invalid);
    }
    let mut address = if authority.parse::<Ipv6Addr>().is_ok() {
        format!("[{authority}]")
    } else {
        authority.to_owned()
    };
    if scheme.eq_ignore_ascii_case("http") {
        let plain = format!("http://{address}");
        if ServerAddr::parse(&plain, policy).is_ok() {
            return Ok(plain);
        }
        if let Some(host) = address.strip_suffix(":80") {
            address = host.to_owned();
        }
    } else if !scheme.eq_ignore_ascii_case("https") {
        return Err(AddrError::Scheme);
    }
    ServerAddr::parse(&address, policy).map(|_| address)
}

fn is_loopback_ip(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> ServerAddr {
        ServerAddr::parse(s, AddrPolicy::default()).unwrap()
    }

    fn err(s: &str) -> AddrError {
        ServerAddr::parse(s, AddrPolicy::default()).unwrap_err()
    }

    #[test]
    fn accepted_forms_share_one_key() {
        for s in [
            "chat.example.org",
            "chat.example.org:443",
            "https://chat.example.org",
            "https://Chat.Example.ORG/",
            "https://chat.example.org:443/",
        ] {
            let a = ok(s);
            assert_eq!(a.key().as_str(), "chat.example.org", "{s}");
            assert_eq!(a.origin().as_str(), "https://chat.example.org/");
            assert!(a.is_tls());
        }
        assert_eq!(
            ok("chat.example.org:8443").key().as_str(),
            "chat.example.org:8443"
        );
        assert_eq!(ok("[::1]:8443").key().as_str(), "[::1]:8443");
        assert_eq!(ok("[::1]").key().as_str(), "::1");
    }

    #[test]
    fn hosts_are_keyed_in_punycode() {
        assert_eq!(ok("bücher.example").key().as_str(), "xn--bcher-kva.example");
    }

    #[test]
    fn net_1_vectors_are_refused() {
        assert_eq!(err(""), AddrError::Empty);
        assert_eq!(err(" chat.example.org"), AddrError::BadCharacters);
        assert_eq!(err("chat.example.org\n"), AddrError::BadCharacters);
        assert_eq!(err("chat\u{7}.org"), AddrError::BadCharacters);
        assert_eq!(err("user@chat.example.org"), AddrError::Userinfo);
        assert_eq!(err("https://u:p@chat.example.org"), AddrError::Userinfo);
        assert_eq!(err("ftp://chat.example.org"), AddrError::Scheme);
        assert_eq!(err("wss://chat.example.org"), AddrError::Scheme);
        assert_eq!(err("https://chat.example.org/api"), AddrError::Path);
        assert_eq!(err("https://chat.example.org/?x=1"), AddrError::Path);
        assert_eq!(err("https://chat.example.org/#f"), AddrError::Path);
        assert_eq!(err("https://"), AddrError::Invalid);
        assert_eq!(err("chat.example.org:0"), AddrError::Invalid);
        assert_eq!(err("chat.example.org:99999"), AddrError::Invalid);
    }

    #[test]
    fn typed_and_pasted_addresses_lead_to_the_server() {
        let typed = |s: &str| ServerAddr::parse_typed(s, AddrPolicy::default());
        for s in [
            " chat.example.org ",
            "http://chat.example.org",
            "HTTPS://chat.example.org/invite/abcd?x=1#f",
            "chat.example.org/invite/abcd",
            "chat.example.org?x",
        ] {
            let a = typed(s).unwrap();
            assert_eq!(a.origin().as_str(), "https://chat.example.org/", "{s}");
        }
        assert_eq!(
            typed("http://chat.example.org:8443/")
                .unwrap()
                .origin()
                .as_str(),
            "https://chat.example.org:8443/"
        );
        for s in [
            "2001:db8::1",
            "http://[2001:db8::1]/x",
            "https://2001:db8::1",
        ] {
            assert_eq!(typed(s).unwrap().key().as_str(), "2001:db8::1", "{s}");
        }
        for s in [
            "https:/chat.example.org",
            "https//chat.example.org",
            "http:/chat.example.org/x",
            "https://https://chat.example.org",
        ] {
            assert_eq!(typed(s).unwrap_err(), AddrError::Invalid, "{s}");
        }
        assert_eq!(
            typed("http://chat.example.org:80/").unwrap().port(),
            443,
            "the port of plain http goes with it"
        );
        let kept = |s: &str| typed_address(s, AddrPolicy::default()).unwrap();
        assert_eq!(
            kept(" https://Bücher.example:8443/i/abcd "),
            "Bücher.example:8443"
        );
        assert_eq!(kept("fd00::1"), "[fd00::1]");
        assert_eq!(typed("::443").unwrap().port(), 443);
        assert_eq!(typed("fd00::443").unwrap().key().as_str(), "fd00::443");
        assert_eq!(typed("  ").unwrap_err(), AddrError::Empty);
        assert_eq!(typed("https:///x").unwrap_err(), AddrError::Empty);
        assert_eq!(
            typed("ftp://chat.example.org").unwrap_err(),
            AddrError::Scheme
        );
        assert_eq!(
            typed("https://u:p@chat.example.org/x").unwrap_err(),
            AddrError::Userinfo
        );
        assert_eq!(typed("chat example").unwrap_err(), AddrError::BadCharacters);
        let dev = AddrPolicy {
            allow_plain_loopback: true,
        };
        assert!(
            !ServerAddr::parse_typed("http://127.0.0.1:8080/", dev)
                .unwrap()
                .is_tls()
        );
        assert!(
            ServerAddr::parse_typed("http://chat.example.org", dev)
                .unwrap()
                .is_tls()
        );
    }

    #[test]
    fn plain_http_only_to_loopback_ip_in_developer_mode() {
        let dev = AddrPolicy {
            allow_plain_loopback: true,
        };
        assert_eq!(err("http://127.0.0.1:8080"), AddrError::PlainHttp);
        let a = ServerAddr::parse("http://127.0.0.1:8080", dev).unwrap();
        assert!(!a.is_tls());
        assert_eq!(
            a.ws_url().unwrap().as_str(),
            "ws://127.0.0.1:8080/api/v1/ws"
        );
        assert!(ServerAddr::parse("http://[::1]:8080", dev).is_ok());
        assert_eq!(
            ServerAddr::parse("http://localhost:8080", dev).unwrap_err(),
            AddrError::PlainHttp
        );
        assert_eq!(
            ServerAddr::parse("http://chat.example.org", dev).unwrap_err(),
            AddrError::PlainHttp
        );
    }

    #[test]
    fn tls_8_references_stay_on_the_origin() {
        let a = ok("chat.example.org:8443");
        assert_eq!(
            a.resolve("/api/v1/files/7").unwrap().as_str(),
            "https://chat.example.org:8443/api/v1/files/7"
        );
        for bad in [
            "https://evil.example/x",
            "//evil.example/x",
            "api/v1/files/7",
            "/\\evil.example",
            "/api v1",
            "",
            "javascript:alert(1)",
        ] {
            assert!(
                matches!(a.resolve(bad), Err(TransportError::ForeignOrigin)),
                "{bad}"
            );
        }
        assert_eq!(
            a.ws_url().unwrap().as_str(),
            "wss://chat.example.org:8443/api/v1/ws"
        );
    }
}
