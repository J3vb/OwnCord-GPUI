// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! Where a hop may go: the block list and classifier, the URL and address
//! checks, and the resolvers that pin a client to the vetted addresses.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use url::{Host, Url};

use super::Failure;
use super::handles::MAX_URL_BYTES;

// --- Classifier ----------------------------------------------------------------

/// OwnCord's `Server/safefetch/classify.go` `blockedPrefixes`, IPv4 half,
/// row for row.
const BLOCKED_V4: &[([u8; 4], u8, &str)] = &[
    ([0, 0, 0, 0], 8, "this-network (RFC1122)"),
    ([10, 0, 0, 0], 8, "private (RFC1918)"),
    ([100, 64, 0, 0], 10, "carrier-grade NAT (RFC6598)"),
    ([127, 0, 0, 0], 8, "loopback"),
    ([169, 254, 0, 0], 16, "link-local (RFC3927)"),
    ([172, 16, 0, 0], 12, "private (RFC1918)"),
    ([192, 0, 0, 0], 24, "IETF protocol assignments (RFC6890)"),
    ([192, 0, 2, 0], 24, "documentation TEST-NET-1 (RFC5737)"),
    (
        [192, 88, 99, 0],
        24,
        "deprecated 6to4 relay anycast (RFC7526)",
    ),
    ([192, 168, 0, 0], 16, "private (RFC1918)"),
    ([198, 18, 0, 0], 15, "benchmarking (RFC2544)"),
    ([198, 51, 100, 0], 24, "documentation TEST-NET-2 (RFC5737)"),
    ([203, 0, 113, 0], 24, "documentation TEST-NET-3 (RFC5737)"),
    ([224, 0, 0, 0], 4, "multicast (RFC5771)"),
    (
        [240, 0, 0, 0],
        4,
        "reserved (RFC1112), including the limited broadcast address",
    ),
];

/// The IPv6 half. IPv4-mapped addresses never reach it: `classify_addr`
/// unmaps first, so ::ffff:10.0.0.1 is judged as 10.0.0.1.
const BLOCKED_V6: &[([u16; 8], u8, &str)] = &[
    ([0, 0, 0, 0, 0, 0, 0, 0], 128, "unspecified"),
    ([0, 0, 0, 0, 0, 0, 0, 1], 128, "loopback"),
    (
        [0x64, 0xff9b, 1, 0, 0, 0, 0, 0],
        48,
        "local-use IPv4/IPv6 translation (RFC8215)",
    ),
    ([0x100, 0, 0, 0, 0, 0, 0, 0], 64, "discard-only (RFC6666)"),
    (
        [0x2001, 0, 0, 0, 0, 0, 0, 0],
        23,
        "IETF protocol assignments, including Teredo and IPv6 benchmarking (RFC2928)",
    ),
    ([0x2001, 0x20, 0, 0, 0, 0, 0, 0], 28, "ORCHIDv2 (RFC7343)"),
    (
        [0xfec0, 0, 0, 0, 0, 0, 0, 0],
        10,
        "deprecated site-local (RFC3879)",
    ),
    (
        [0, 0, 0, 0, 0, 0, 0, 0],
        96,
        "deprecated IPv4-compatible (RFC4291)",
    ),
    (
        [0x2001, 0xdb8, 0, 0, 0, 0, 0, 0],
        32,
        "documentation (RFC3849)",
    ),
    ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16, "6to4 (RFC3056)"),
    ([0x3fff, 0, 0, 0, 0, 0, 0, 0], 20, "documentation (RFC9637)"),
    (
        [0x5f00, 0, 0, 0, 0, 0, 0, 0],
        16,
        "SRv6 segment routing (RFC9602)",
    ),
    ([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7, "unique local (RFC4193)"),
    ([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10, "link-local (RFC4291)"),
    ([0xff00, 0, 0, 0, 0, 0, 0, 0], 8, "multicast (RFC4291)"),
];

/// RFC 6052's well-known NAT64 prefix, 64:ff9b::/96: unwrapped, not blocked.
/// The embedded IPv4 address is what a translator delivers to, so that is
/// what gets classified (classify.go's `nat64WellKnown`).
const NAT64_WELL_KNOWN: ([u16; 8], u8) = ([0x64, 0xff9b, 0, 0, 0, 0, 0, 0], 96);

pub(super) fn v4_in(addr: Ipv4Addr, net: [u8; 4], len: u8) -> bool {
    let mask = u32::MAX.checked_shl(32 - u32::from(len)).unwrap_or(0);
    u32::from(addr) & mask == u32::from(Ipv4Addr::from(net)) & mask
}

pub(super) fn v6_in(addr: Ipv6Addr, net: [u16; 8], len: u8) -> bool {
    let mask = u128::MAX.checked_shl(128 - u32::from(len)).unwrap_or(0);
    u128::from(addr) & mask == u128::from(Ipv6Addr::from(net)) & mask
}

/// `Ok` when `ip` is a globally routable unicast address the broker may
/// dial, otherwise the reason it is refused. The Rust twin of OwnCord's
/// `safefetch.ClassifyAddr`.
pub(super) fn classify_addr(ip: IpAddr) -> Result<(), &'static str> {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => {
            // Unmap before anything else, or every IPv4 rule is bypassed by
            // respelling the address as ::ffff:a.b.c.d.
            if let Some(v4) = v6.to_ipv4_mapped() {
                return classify_v4(v4);
            }
            if v6_in(v6, NAT64_WELL_KNOWN.0, NAT64_WELL_KNOWN.1) {
                let [.., a, b, c, d] = v6.octets();
                return classify_v4(Ipv4Addr::new(a, b, c, d));
            }
            for (net, len, why) in BLOCKED_V6 {
                if v6_in(v6, *net, *len) {
                    return Err(why);
                }
            }
            // Belt and braces, as in classify.go: the std predicates catch
            // the same classes from another angle.
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return Err("not global unicast");
            }
            Ok(())
        }
    }
}

fn classify_v4(v4: Ipv4Addr) -> Result<(), &'static str> {
    for (net, len, why) in BLOCKED_V4 {
        if v4_in(v4, *net, *len) {
            return Err(why);
        }
    }
    if v4.is_loopback()
        || v4.is_unspecified()
        || v4.is_multicast()
        || v4.is_link_local()
        || v4.is_private()
        || v4.is_broadcast()
    {
        return Err("not global unicast");
    }
    Ok(())
}

// --- Destination policy ----------------------------------------------------------

/// What a hop may be. Production is `Policy::PRODUCTION`; the only other
/// policies are in this module's tests, which need plain HTTP on loopback to
/// run a local server.
#[derive(Clone, Copy)]
pub(super) struct Policy {
    pub(super) allow_http: bool,
    pub(super) port_allowed: fn(u16) -> bool,
    pub(super) classify: fn(IpAddr) -> Result<(), &'static str>,
}

impl Policy {
    pub(super) const PRODUCTION: Policy = Policy {
        allow_http: false,
        port_allowed: |port| port == 443,
        classify: classify_addr,
    };
}

/// Parse `raw` and refuse it unless it is a permitted scheme and port with a
/// host and no embedded credentials.
pub(super) fn vet_url(policy: &Policy, raw: &str) -> Result<Url, Failure> {
    if raw.len() > MAX_URL_BYTES {
        return Err(Failure::BlockedDestination);
    }
    let url = Url::parse(raw).map_err(|_| Failure::BlockedDestination)?;
    let scheme_ok = url.scheme() == "https" || (policy.allow_http && url.scheme() == "http");
    if !scheme_ok || !url.username().is_empty() || url.password().is_some() {
        return Err(Failure::BlockedDestination);
    }
    let port = url
        .port_or_known_default()
        .ok_or(Failure::BlockedDestination)?;
    if url.host().is_none() || !(policy.port_allowed)(port) {
        return Err(Failure::BlockedDestination);
    }
    Ok(url)
}

/// Resolve the hop's host and classify every answer. An IP literal is
/// classified directly and never resolved.
pub(super) async fn vet_addrs(policy: &Policy, url: &Url) -> Result<Vec<SocketAddr>, Failure> {
    let port = url
        .port_or_known_default()
        .ok_or(Failure::BlockedDestination)?;
    let addrs: Vec<SocketAddr> = match url.host() {
        Some(Host::Ipv4(ip)) => vec![SocketAddr::new(IpAddr::V4(ip), port)],
        Some(Host::Ipv6(ip)) => vec![SocketAddr::new(IpAddr::V6(ip), port)],
        Some(Host::Domain(name)) => tokio::net::lookup_host((name, port))
            .await
            .map_err(|_| Failure::Unavailable)?
            .collect(),
        None => return Err(Failure::BlockedDestination),
    };
    if addrs.is_empty() {
        return Err(Failure::Unavailable);
    }
    // Every answer, not the first that works: one poisoned record among ten
    // refuses the request, or an attacker retries until ordering favours them.
    if addrs
        .iter()
        .any(|addr| (policy.classify)(addr.ip()).is_err())
    {
        return Err(Failure::BlockedDestination);
    }
    Ok(addrs)
}

/// The client's only resolver: it answers for the one host this hop vetted,
/// with exactly the addresses that were vetted, and fails closed for any
/// other name. There is no second, unconstrained lookup to rebind.
pub(super) struct VettedResolver {
    pub(super) host: String,
    pub(super) addrs: Vec<SocketAddr>,
    pub(super) classify: fn(IpAddr) -> Result<(), &'static str>,
}

impl reqwest::dns::Resolve for VettedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let answer = if name.as_str() == self.host
            && self.addrs.iter().all(|a| (self.classify)(a.ip()).is_ok())
        {
            let addrs: reqwest::dns::Addrs = Box::new(self.addrs.clone().into_iter());
            Ok(addrs)
        } else {
            Err(format!("{} was not vetted for this hop", name.as_str()).into())
        };
        Box::pin(std::future::ready(answer))
    }
}

/// The resolver of a client whose hop names an IP literal: nothing is ever
/// looked up, so no client holds the system resolver.
pub(super) struct NoResolver;

impl reqwest::dns::Resolve for NoResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let answer = Err(format!("{} was not vetted for this hop", name.as_str()).into());
        Box::pin(std::future::ready(answer))
    }
}
