//! The signalling URL of a join (TLS-7, section 9.3).

use owncord_transport::ServerAddr;
use url::{Host, Url};

/// Why a token's URL was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignalUrlRefused {
    /// Not a server path, not a URL, or credentials in it.
    Malformed,
    /// An absolute URL that is neither on the server's host nor a loopback
    /// address of a loopback server.
    ForeignHost,
}

/// Resolves the `url` of a `voice_token` against the server it came from.
///
/// - A server path (`/livekit`, what servers from 3.1 send) becomes
///   `wss://<server host>/livekit` (`ws://` for a plain-http loopback
///   server, NET-2).
/// - An absolute `wss`/`https` URL is accepted only on the server's own host
///   key, so the server pin applies.
/// - A plain `ws`/`http` URL is accepted only when both it and the server are
///   on this machine (`owncord_parse::voice::validate_voice_url`).
pub(crate) fn signal_url(server: &ServerAddr, url: &str) -> Result<Url, SignalUrlRefused> {
    if url.starts_with('/') {
        let mut resolved = server
            .resolve(url)
            .map_err(|_| SignalUrlRefused::Malformed)?;
        let scheme = if server.is_tls() { "wss" } else { "ws" };
        resolved
            .set_scheme(scheme)
            .map_err(|()| SignalUrlRefused::Malformed)?;
        return Ok(resolved);
    }
    let mut parsed = Url::parse(url).map_err(|_| SignalUrlRefused::Malformed)?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SignalUrlRefused::Malformed);
    }
    match parsed.scheme() {
        "wss" | "https" => {
            let same_host = owncord_parse::pins::url_cert_store_key(&parsed)
                .is_some_and(|key| key == server.key().as_str());
            if !same_host {
                return Err(SignalUrlRefused::ForeignHost);
            }
            parsed
                .set_scheme("wss")
                .map_err(|()| SignalUrlRefused::Malformed)?;
            Ok(parsed)
        }
        "ws" | "http" => {
            if !is_loopback(server.origin())
                || owncord_parse::voice::validate_voice_url(url).is_err()
            {
                return Err(SignalUrlRefused::ForeignHost);
            }
            parsed
                .set_scheme("ws")
                .map_err(|()| SignalUrlRefused::Malformed)?;
            Ok(parsed)
        }
        _ => Err(SignalUrlRefused::Malformed),
    }
}

fn is_loopback(origin: &Url) -> bool {
    match origin.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_transport::AddrPolicy;

    fn server(addr: &str) -> ServerAddr {
        ServerAddr::parse(
            addr,
            AddrPolicy {
                allow_plain_loopback: true,
            },
        )
        .unwrap()
    }

    #[test]
    fn a_server_path_goes_to_the_server_host_over_wss() {
        let s = server("chat.example.org:8443");
        assert_eq!(
            signal_url(&s, "/livekit").unwrap().as_str(),
            "wss://chat.example.org:8443/livekit"
        );
        let local = server("http://127.0.0.1:8080");
        assert_eq!(
            signal_url(&local, "/livekit").unwrap().as_str(),
            "ws://127.0.0.1:8080/livekit"
        );
    }

    #[test]
    fn absolute_urls_must_name_the_server_host_key() {
        let s = server("chat.example.org");
        assert_eq!(
            signal_url(&s, "https://chat.example.org/livekit")
                .unwrap()
                .as_str(),
            "wss://chat.example.org/livekit"
        );
        assert!(signal_url(&s, "wss://chat.example.org:443/livekit").is_ok());
        for (url, why) in [
            (
                "wss://chat.example.org:8443/livekit",
                SignalUrlRefused::ForeignHost,
            ),
            ("wss://evil.example/livekit", SignalUrlRefused::ForeignHost),
            ("//evil.example/livekit", SignalUrlRefused::Malformed),
            ("/\\evil.example", SignalUrlRefused::Malformed),
            (
                "wss://u:p@chat.example.org/livekit",
                SignalUrlRefused::Malformed,
            ),
            ("file:///etc/passwd", SignalUrlRefused::Malformed),
            ("livekit", SignalUrlRefused::Malformed),
        ] {
            assert_eq!(signal_url(&s, url), Err(why), "{url}");
        }
    }

    #[test]
    fn a_plain_loopback_url_needs_a_loopback_server() {
        let remote = server("chat.example.org");
        assert_eq!(
            signal_url(&remote, "ws://127.0.0.1:7880"),
            Err(SignalUrlRefused::ForeignHost)
        );
        let local = server("http://127.0.0.1:8080");
        assert_eq!(
            signal_url(&local, "http://localhost:7880")
                .unwrap()
                .as_str(),
            "ws://localhost:7880/"
        );
        assert_eq!(
            signal_url(&local, "ws://192.168.1.10:7880"),
            Err(SignalUrlRefused::ForeignHost)
        );
    }
}
