// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! The external-content broker (EXT-2..EXT-4, D-159).
//!
//! Every automatic fetch of content a message author (or a fetched page)
//! named comes through here: link previews, oEmbed titles, OG images, inline
//! images, GIFs, external avatars. Callers get a typed minimum:
//!
//! - parse: https on 443 only, no embedded credentials;
//! - resolve: every A/AAAA answer, each classified with the full block list
//!   of OwnCord's `Server/safefetch`; one bad answer refuses the hop;
//! - dial: only the vetted addresses, hostname kept for SNI and the
//!   certificate check (web PKI roots, never the TOFU pin); the resolver
//!   fails closed for any other name, so nothing is looked up twice;
//! - redirects: never automatic; at most three followed by hand,
//!   each hop re-running parse, resolve and classify;
//! - bounds: a total deadline (the wait for a permit included), a streaming
//!   byte ceiling, a content-type allowlist checked against the sniffed type
//!   for images, a concurrency cap (with a smaller share per partition) and
//!   a process-wide in-flight byte budget;
//! - output: title, description, site name, dimensions and an opaque image
//!   handle; never a status, header, body or the remote image URL.
//!
//! OwnCord's Go classifier (`Server/safefetch/classify.go`) is the
//! specification. The lists share no code, so they share a test corpus:
//! `tests/fixtures/classify_vectors.json`, a copy of OwnCord's.
//!
//! A partition is one server's view (the caller names it, for example by
//! server key). Cache entries, image handles and pooled connections belong to
//! one partition and never answer for another. Several partitions are open
//! at once: [`Broker::open_partition`] opens one, [`Broker::end_partition`]
//! drops it, and a call for a partition that is not open is refused.
//!
//! The server's own files are NOT fetched here: they go through the pinned
//! [`crate::Transport`]. The two paths have opposite trust models, and there
//! is deliberately no "is this the server?" branch in this file.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rustls::{ClientConfig, RootCertStore};
use tokio::sync::Semaphore;
use url::{Host, Url};

use crate::provider::crypto_provider;

// --- Policy constants --------------------------------------------------------

/// A known-crawler User-Agent: some sites serve Open Graph tags only to
/// crawlers they recognise. It never carries an OwnCord version (EXT-4):
/// every preview goes from the viewer's machine to a host the message author
/// chose, and a version string would pair each viewer's IP with their build.
const USER_AGENT: &str = "facebookexternalhit/1.1";

/// Redirects followed by hand before the fetch is refused.
const MAX_REDIRECTS: usize = 3;
/// Concurrent broker fetches across the whole process.
const MAX_CONCURRENT: usize = 6;
/// Concurrent fetches of one partition, so one slow server's links cannot
/// hold every permit and starve the other servers' previews.
const MAX_CONCURRENT_PER_PARTITION: usize = 3;
/// Entries the result cache holds at most, whatever their bytes.
const MAX_CACHE_ENTRIES: usize = 8192;
/// HTTP clients kept for reuse across all partitions, one per partition,
/// host and vetted address set, so a run of fetches from one host (a page of
/// GIFs) shares its open connections instead of a fresh TCP and TLS
/// handshake each.
const MAX_CLIENTS: usize = 16;

/// Every limit a fetch is bounded by. Production uses `Limits::PRODUCTION`;
/// tests shrink them to hit the boundaries without megabytes of fixtures.
#[derive(Clone, Copy)]
struct Limits {
    /// How much of an HTML page is read and parsed. Past this the read stops
    /// and the prefix is parsed.
    html_bytes: usize,
    /// An oEmbed document larger than this is refused.
    json_bytes: usize,
    /// An image larger than this is refused.
    image_bytes: usize,
    /// Bytes all in-flight fetches may hold at once (the aggregate
    /// cross-caller budget).
    in_flight_bytes: usize,
    /// Bytes the result cache may hold across all partitions; eviction is
    /// byte-weighted LRU.
    cache_bytes: usize,
    page_deadline: Duration,
    image_deadline: Duration,
}

impl Limits {
    const PRODUCTION: Limits = Limits {
        html_bytes: 50_000,
        json_bytes: 64 * 1024,
        image_bytes: 16 * 1024 * 1024,
        in_flight_bytes: 64 * 1024 * 1024,
        cache_bytes: 64 * 1024 * 1024,
        page_deadline: Duration::from_secs(5),
        image_deadline: Duration::from_secs(15),
    };
}

/// Raster types an image fetch may return, by sniffed signature. SVG is
/// absent on purpose: it is the one image type that can carry script.
const IMAGE_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/bmp",
];

// --- Failures ------------------------------------------------------------------

/// The refusal classes a caller can tell apart. Nothing more specific is
/// exposed: why a destination was refused is not something message-driven
/// code gets to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The URL or one of its resolved addresses is not a permitted
    /// destination.
    BlockedDestination,
    /// More than three redirects.
    TooManyRedirects,
    /// The body (or the in-flight byte budget) is over its limit.
    Oversized,
    /// The content type is not allowed, or the bytes are not what it claims.
    WrongType,
    /// The image handle is unknown in this partition (forgotten, or the
    /// partition ended).
    ExpiredHandle,
    /// Network failure, timeout or an unsuccessful status.
    Unavailable,
}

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

fn v4_in(addr: Ipv4Addr, net: [u8; 4], len: u8) -> bool {
    let mask = u32::MAX.checked_shl(32 - u32::from(len)).unwrap_or(0);
    u32::from(addr) & mask == u32::from(Ipv4Addr::from(net)) & mask
}

fn v6_in(addr: Ipv6Addr, net: [u16; 8], len: u8) -> bool {
    let mask = u128::MAX.checked_shl(128 - u32::from(len)).unwrap_or(0);
    u128::from(addr) & mask == u128::from(Ipv6Addr::from(net)) & mask
}

/// `Ok` when `ip` is a globally routable unicast address the broker may
/// dial, otherwise the reason it is refused. The Rust twin of OwnCord's
/// `safefetch.ClassifyAddr`.
pub(crate) fn classify_addr(ip: IpAddr) -> Result<(), &'static str> {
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
struct Policy {
    allow_http: bool,
    port_allowed: fn(u16) -> bool,
    classify: fn(IpAddr) -> Result<(), &'static str>,
}

impl Policy {
    const PRODUCTION: Policy = Policy {
        allow_http: false,
        port_allowed: |port| port == 443,
        classify: classify_addr,
    };
}

/// Parse `raw` and refuse it unless it is a permitted scheme and port with a
/// host and no embedded credentials.
fn vet_url(policy: &Policy, raw: &str) -> Result<Url, Failure> {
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
async fn vet_addrs(policy: &Policy, url: &Url) -> Result<Vec<SocketAddr>, Failure> {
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
struct VettedResolver {
    host: String,
    addrs: Vec<SocketAddr>,
    classify: fn(IpAddr) -> Result<(), &'static str>,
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
struct NoResolver;

impl reqwest::dns::Resolve for NoResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let answer = Err(format!("{} was not vetted for this hop", name.as_str()).into());
        Box::pin(std::future::ready(answer))
    }
}

/// The Mozilla root list (EXT-4): external sites are checked as a browser
/// would, never against a server pin.
pub(crate) fn web_pki_roots() -> Arc<RootCertStore> {
    static ROOTS: OnceLock<Arc<RootCertStore>> = OnceLock::new();
    Arc::clone(ROOTS.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(roots)
    }))
}

/// A fresh web-PKI TLS config per client, so session tickets are never
/// shared between clients (and so between partitions).
pub(crate) fn web_pki_config(roots: Arc<RootCertStore>) -> Option<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Some(config)
}

// --- Budgets and cache -----------------------------------------------------------

/// A process-wide byte budget shared by every in-flight fetch: a reader
/// reserves each chunk before keeping it, and a read that would take the
/// total past the limit is refused rather than queued.
struct ByteBudget {
    limit: usize,
    used: AtomicUsize,
}

impl ByteBudget {
    fn new(limit: usize) -> Self {
        Self {
            limit,
            used: AtomicUsize::new(0),
        }
    }

    fn try_reserve(&self, n: usize) -> bool {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(n).filter(|total| *total <= self.limit)
            })
            .is_ok()
    }

    fn release(&self, n: usize) {
        self.used.fetch_sub(n, Ordering::AcqRel);
    }
}

/// What one fetch holds against the budget; returned to it on drop.
struct Reservation<'a> {
    budget: &'a ByteBudget,
    held: usize,
}

impl Reservation<'_> {
    fn grow(&mut self, n: usize) -> bool {
        if !self.budget.try_reserve(n) {
            return false;
        }
        self.held += n;
        true
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.budget.release(self.held);
    }
}

/// A fetched page reduced to the fields a preview may carry. Cached with the
/// image URL; the handle a caller sees is minted per answer.
#[derive(Clone, Debug, Default, PartialEq)]
struct PreviewData {
    title: Option<String>,
    description: Option<String>,
    site_name: Option<String>,
    image_url: Option<String>,
    image_width: Option<u32>,
    image_height: Option<u32>,
}

impl PreviewData {
    fn weight(&self) -> usize {
        64 + [
            &self.title,
            &self.description,
            &self.site_name,
            &self.image_url,
        ]
        .iter()
        .map(|s| s.as_ref().map_or(0, String::len))
        .sum::<usize>()
    }
}

#[derive(Clone)]
enum Cached {
    Preview(PreviewData),
    Image(Arc<Vec<u8>>),
}

impl Cached {
    fn weight(&self) -> usize {
        match self {
            Cached::Preview(p) => p.weight(),
            Cached::Image(bytes) => bytes.len(),
        }
    }
}

type CacheKey = (String, String);

/// What one entry costs the budget: its value, plus its key, which is held
/// twice (in `entries` and in `order`).
fn entry_weight(key: &CacheKey, value: &Cached) -> usize {
    value.weight() + 2 * (key.0.len() + key.1.len())
}

/// Byte-weighted LRU keyed by (partition, kind + URL), one budget and one
/// entry cap for all partitions. The partition is part of the key, not a
/// filter on the way out, so one server's previews can never answer for
/// another's. `order` indexes the entries by last use, so an eviction takes
/// the oldest without scanning.
struct ByteCache {
    budget: usize,
    max_entries: usize,
    used: usize,
    tick: u64,
    entries: HashMap<CacheKey, (Cached, u64)>,
    order: BTreeMap<u64, CacheKey>,
}

impl ByteCache {
    fn new(budget: usize) -> Self {
        Self {
            budget,
            max_entries: MAX_CACHE_ENTRIES,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn get(&mut self, partition: &str, key: &str) -> Option<Cached> {
        let k = (partition.to_owned(), key.to_owned());
        let entry = self.entries.get_mut(&k)?;
        self.tick += 1;
        self.order.remove(&entry.1);
        entry.1 = self.tick;
        self.order.insert(self.tick, k);
        Some(entry.0.clone())
    }

    fn put(&mut self, partition: &str, key: &str, value: Cached) {
        let k = (partition.to_owned(), key.to_owned());
        let weight = entry_weight(&k, &value);
        if weight > self.budget {
            return;
        }
        self.tick += 1;
        if let Some((old, old_tick)) = self.entries.insert(k.clone(), (value, self.tick)) {
            self.used = self.used.saturating_sub(entry_weight(&k, &old));
            self.order.remove(&old_tick);
        }
        self.order.insert(self.tick, k);
        self.used += weight;
        while self.used > self.budget || self.entries.len() > self.max_entries {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((evicted, _)) = self.entries.remove(&oldest) {
                self.used = self.used.saturating_sub(entry_weight(&oldest, &evicted));
            }
        }
    }

    /// Drop every entry of one partition; the others keep theirs.
    fn drop_partition(&mut self, partition: &str) {
        let mut freed = 0;
        self.entries.retain(|k, (value, _)| {
            let keep = k.0 != partition;
            if !keep {
                freed += entry_weight(k, value);
            }
            keep
        });
        self.order.retain(|_, (p, _)| p != partition);
        self.used = self.used.saturating_sub(freed);
    }
}

/// An opaque name for a preview image. It names a vetted URL without handing
/// the URL to the caller, and only the partition it was minted for accepts
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageHandle(String);

/// What [`Broker::image`] fetches.
#[derive(Clone, Copy, Debug)]
pub enum ImageRef<'a> {
    /// A handle from an [`ExternalPreview`] of the same partition.
    Handle(&'a ImageHandle),
    /// A URL the caller already holds (an image link in a message, a GIF).
    Url(&'a str),
}

/// Handles kept per partition before the oldest is forgotten; a forgotten
/// handle's image is refused as expired, and the caller asks once more for
/// the preview.
const MAX_HANDLES: usize = 4096;
/// A longer URL is refused before any work, and a longer preview image URL
/// is dropped. This bounds what `Handles` and the cache keys hold.
const MAX_URL_BYTES: usize = 2048;

/// One partition's handles, oldest first. One URL has one handle, so
/// asking for the same preview again does not use up the cap.
struct Handles {
    by_id: HashMap<String, String>,
    by_url: HashMap<String, String>,
    order: VecDeque<String>,
}

impl Handles {
    fn new() -> Self {
        Self {
            by_id: HashMap::new(),
            by_url: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn insert(&mut self, id: String, url: String) {
        self.by_url.insert(url.clone(), id.clone());
        self.by_id.insert(id.clone(), url);
        self.order.push_back(id);
        if self.order.len() > MAX_HANDLES
            && let Some(old) = self.order.pop_front()
            && let Some(url) = self.by_id.remove(&old)
        {
            self.by_url.remove(&url);
        }
    }
}

/// An open partition. `generation` tells a request that started before an
/// [`Broker::end_partition`] from one that started after it, so a late
/// result never lands in a partition that was ended (and maybe opened
/// again). `gate` is its share of the process-wide permits.
struct Live {
    generation: u64,
    handles: Handles,
    gate: Arc<Semaphore>,
}

/// Everything partitioned, under one lock.
struct State {
    next_generation: u64,
    /// Handle ids are unique across partitions and generations, so a handle
    /// from one partition can never name another's image.
    next_handle: u64,
    live: HashMap<String, Live>,
    cache: ByteCache,
}

impl State {
    fn is_current(&self, partition: &str, generation: u64) -> bool {
        self.live
            .get(partition)
            .is_some_and(|l| l.generation == generation)
    }

    /// The handle for `url` in this partition: the one it already has, or a
    /// new one. `None` once the partition ended or was opened again.
    fn mint(&mut self, partition: &str, generation: u64, url: String) -> Option<ImageHandle> {
        let live = self
            .live
            .get_mut(partition)
            .filter(|l| l.generation == generation)?;
        if let Some(id) = live.handles.by_url.get(&url) {
            return Some(ImageHandle(id.clone()));
        }
        self.next_handle += 1;
        let id = format!("h{:x}", self.next_handle);
        live.handles.insert(id.clone(), url);
        Some(ImageHandle(id))
    }
}

// --- The broker -------------------------------------------------------------------

/// The answer to [`Broker::preview`]: the typed minimum, nothing else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalPreview {
    /// `og:title`, else the page's `<title>`, else an oEmbed `title`.
    pub title: Option<String>,
    /// `og:description`, else `description`.
    pub description: Option<String>,
    /// `og:site_name`.
    pub site_name: Option<String>,
    /// The `og:image`, fetched later with [`ImageRef::Handle`].
    pub image: Option<ImageHandle>,
    /// `og:image:width`.
    pub image_width: Option<u32>,
    /// `og:image:height`.
    pub image_height: Option<u32>,
}

#[derive(Clone, Copy, PartialEq)]
enum Want {
    Page,
    Image,
}

struct Fetched {
    body: Vec<u8>,
    content_type: String,
    url: Url,
}

/// What a fetch found once it held its permits: the answer another caller
/// cached in the meantime, or a body of its own.
enum Got {
    Hit(Cached),
    Fresh(Fetched),
}

/// A client answers only for the partition, host, port and addresses in its
/// key, so a pooled connection is always to an address in the hop's current
/// vetted answer (a changed DNS answer gets a new client, never an old
/// connection) and never shared between partitions.
type ClientKey = (String, String, u16, Vec<SocketAddr>);

/// How long an unused connection stays open.
const CLIENT_IDLE: Duration = Duration::from_secs(30);

struct Clients {
    /// Least recently used first.
    order: VecDeque<ClientKey>,
    by_key: HashMap<ClientKey, reqwest::Client>,
}

impl Clients {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            by_key: HashMap::new(),
        }
    }

    fn get(&mut self, key: &ClientKey) -> Option<reqwest::Client> {
        let client = self.by_key.get(key)?.clone();
        if let Some(at) = self.order.iter().position(|k| k == key)
            && let Some(used) = self.order.remove(at)
        {
            self.order.push_back(used);
        }
        Some(client)
    }

    fn insert(&mut self, key: ClientKey, client: reqwest::Client) {
        if self.by_key.insert(key.clone(), client).is_none() {
            self.order.push_back(key);
        }
        while self.order.len() > MAX_CLIENTS {
            if let Some(oldest) = self.order.pop_front() {
                self.by_key.remove(&oldest);
            }
        }
    }

    fn drop_partition(&mut self, partition: &str) {
        self.order.retain(|k| k.0 != partition);
        self.by_key.retain(|k, _| k.0 != partition);
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The external-content broker: one per process, shared by every server
/// session (EXT-2..EXT-4). Consent (EXT-1) is checked by the caller.
pub struct Broker {
    policy: Policy,
    limits: Limits,
    /// The only roots a broker client trusts: the web PKI in production.
    roots: Arc<RootCertStore>,
    gate: Semaphore,
    in_flight: ByteBudget,
    /// Lock order: `state` before `clients`.
    state: Mutex<State>,
    clients: Mutex<Clients>,
}

impl Default for Broker {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Broker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broker").finish_non_exhaustive()
    }
}

impl Broker {
    /// The production broker.
    #[must_use]
    pub fn new() -> Self {
        Self::with(Policy::PRODUCTION, Limits::PRODUCTION, web_pki_roots())
    }

    fn with(policy: Policy, limits: Limits, roots: Arc<RootCertStore>) -> Self {
        Self {
            policy,
            limits,
            roots,
            gate: Semaphore::new(MAX_CONCURRENT),
            in_flight: ByteBudget::new(limits.in_flight_bytes),
            state: Mutex::new(State {
                next_generation: 0,
                next_handle: 0,
                live: HashMap::new(),
                cache: ByteCache::new(limits.cache_bytes),
            }),
            clients: Mutex::new(Clients::new()),
        }
    }

    /// Open `partition` (one server's view) for [`Broker::preview`] and
    /// [`Broker::image`]. Opening an open partition changes nothing.
    pub fn open_partition(&self, partition: &str) {
        let mut state = lock(&self.state);
        if state.live.contains_key(partition) {
            return;
        }
        state.next_generation += 1;
        let generation = state.next_generation;
        state.live.insert(
            partition.to_owned(),
            Live {
                generation,
                handles: Handles::new(),
                gate: Arc::new(Semaphore::new(MAX_CONCURRENT_PER_PARTITION)),
            },
        );
    }

    /// Lock the state with `partition` open and return its generation; a
    /// partition that is not open is refused, so a call that starts after
    /// [`Broker::end_partition`] never brings it back.
    fn opened(&self, partition: &str) -> Result<(MutexGuard<'_, State>, u64), Failure> {
        let state = lock(&self.state);
        let generation = state
            .live
            .get(partition)
            .map(|l| l.generation)
            .ok_or(Failure::Unavailable)?;
        Ok((state, generation))
    }

    /// Lock the state only if `partition` is still in `generation`. A request
    /// that awaited the network may find its partition ended in the meantime;
    /// it must drop its result, never bring the partition back.
    fn current(&self, partition: &str, generation: u64) -> Option<MutexGuard<'_, State>> {
        let state = lock(&self.state);
        state.is_current(partition, generation).then_some(state)
    }

    /// Drop everything `partition` holds: its cache entries, image handles
    /// and pooled connections. Fetches still running for it finish for their
    /// caller but leave nothing behind. Other partitions are untouched.
    pub fn end_partition(&self, partition: &str) {
        let mut state = lock(&self.state);
        if let Some(live) = state.live.remove(partition) {
            // Fetches still queued for a permit give up now.
            live.gate.close();
        }
        state.cache.drop_partition(partition);
        lock(&self.clients).drop_partition(partition);
    }

    /// The typed minimum for `url`: Open Graph for a page, the title for an
    /// oEmbed document, with the preview image as an opaque handle (the same
    /// handle each time for the same image in one partition).
    ///
    /// The page is parsed on the calling task (up to 50 kB of HTML through
    /// the tokenizer): call it on the tokio runtime, never the UI thread.
    ///
    /// # Errors
    ///
    /// A [`Failure`] class, nothing more specific;
    /// [`Failure::Unavailable`] for a partition that is not open.
    pub async fn preview(&self, partition: &str, url: &str) -> Result<ExternalPreview, Failure> {
        if url.len() > MAX_URL_BYTES {
            return Err(Failure::BlockedDestination);
        }
        let key = format!("preview:{url}");
        let (cached, generation) = {
            let (mut state, generation) = self.opened(partition)?;
            (state.cache.get(partition, &key), generation)
        };
        let data = if let Some(Cached::Preview(data)) = cached {
            data
        } else {
            match self
                .fetch(partition, generation, url, Want::Page, &key)
                .await?
            {
                Got::Hit(Cached::Preview(data)) => data,
                Got::Hit(Cached::Image(_)) => return Err(Failure::Unavailable),
                Got::Fresh(fetched) => {
                    let data = reduce_page(&fetched)?;
                    if let Some(mut state) = self.current(partition, generation) {
                        state
                            .cache
                            .put(partition, &key, Cached::Preview(data.clone()));
                    }
                    data
                }
            }
        };
        let image = data
            .image_url
            .and_then(|u| lock(&self.state).mint(partition, generation, u));
        Ok(ExternalPreview {
            title: data.title,
            description: data.description,
            site_name: data.site_name,
            image,
            image_width: data.image_width,
            image_height: data.image_height,
        })
    }

    /// The raw bytes of one vetted raster image, named by a handle from
    /// [`Broker::preview`] or by a URL the caller already holds.
    ///
    /// # Errors
    ///
    /// A [`Failure`] class; [`Failure::ExpiredHandle`] for a handle this
    /// partition does not hold, [`Failure::Unavailable`] for a partition
    /// that is not open.
    pub async fn image(
        &self,
        partition: &str,
        source: ImageRef<'_>,
    ) -> Result<Arc<Vec<u8>>, Failure> {
        let (target, key, generation) = {
            let (mut state, generation) = self.opened(partition)?;
            let target = match source {
                ImageRef::Handle(h) => state
                    .live
                    .get(partition)
                    .and_then(|l| l.handles.by_id.get(&h.0))
                    .cloned()
                    .ok_or(Failure::ExpiredHandle)?,
                ImageRef::Url(u) if u.len() > MAX_URL_BYTES => {
                    return Err(Failure::BlockedDestination);
                }
                ImageRef::Url(u) => u.to_owned(),
            };
            let key = format!("image:{target}");
            if let Some(Cached::Image(bytes)) = state.cache.get(partition, &key) {
                return Ok(bytes);
            }
            (target, key, generation)
        };
        let fetched = match self
            .fetch(partition, generation, &target, Want::Image, &key)
            .await?
        {
            Got::Hit(Cached::Image(bytes)) => return Ok(bytes),
            Got::Hit(Cached::Preview(_)) => return Err(Failure::Unavailable),
            Got::Fresh(fetched) => fetched,
        };
        let bytes = Arc::new(fetched.body);
        if let Some(mut state) = self.current(partition, generation) {
            state
                .cache
                .put(partition, &key, Cached::Image(Arc::clone(&bytes)));
        }
        Ok(bytes)
    }

    /// Fetch `raw` for `partition`, holding one of its own permits and one
    /// of the process-wide ones. `key` is looked up in the cache again once
    /// both are held, so callers queued behind the same URL do not download
    /// it again.
    async fn fetch(
        &self,
        partition: &str,
        generation: u64,
        raw: &str,
        want: Want,
        key: &str,
    ) -> Result<Got, Failure> {
        let deadline = match want {
            Want::Page => self.limits.page_deadline,
            Want::Image => self.limits.image_deadline,
        };
        let own_gate = self
            .current(partition, generation)
            .and_then(|state| state.live.get(partition).map(|l| Arc::clone(&l.gate)))
            .ok_or(Failure::Unavailable)?;
        // The deadline covers the wait for the permits as well as the fetch.
        tokio::time::timeout(deadline, async {
            // The partition's permit first, so a partition at its share
            // waits without holding a process-wide permit.
            let _own = own_gate.acquire().await.map_err(|_| Failure::Unavailable)?;
            let _permit = self
                .gate
                .acquire()
                .await
                .map_err(|_| Failure::Unavailable)?;
            {
                let mut state = self
                    .current(partition, generation)
                    .ok_or(Failure::Unavailable)?;
                if let Some(hit) = state.cache.get(partition, key) {
                    return Ok(Got::Hit(hit));
                }
            }
            let mut reservation = Reservation {
                budget: &self.in_flight,
                held: 0,
            };
            self.follow(partition, generation, raw, want, deadline, &mut reservation)
                .await
                .map(Got::Fresh)
        })
        .await
        .map_err(|_| Failure::Unavailable)?
    }

    fn build_client(&self, url: &Url, addrs: &[SocketAddr]) -> Option<reqwest::Client> {
        let builder = reqwest::Client::builder()
            .tls_backend_preconfigured(web_pki_config(Arc::clone(&self.roots))?)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            // Plain bodies only, whatever features another crate turns on
            // in reqwest: the byte caps count what goes over the wire.
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .no_hickory_dns()
            .referer(false)
            .user_agent(USER_AGENT)
            .pool_idle_timeout(CLIENT_IDLE)
            .https_only(!self.policy.allow_http);
        let builder = match url.host() {
            Some(Host::Domain(name)) => builder.dns_resolver(Arc::new(VettedResolver {
                host: name.to_owned(),
                addrs: addrs.to_vec(),
                classify: self.policy.classify,
            })),
            _ => builder.dns_resolver(Arc::new(NoResolver)),
        };
        builder.build().ok()
    }

    /// The client for one hop: shared with earlier hops of the same
    /// partition to the same host while its vetted addresses are unchanged,
    /// built otherwise. A partition that ended (or was named again since this
    /// fetch began) gets a client that is never pooled.
    fn client_for(
        &self,
        partition: &str,
        generation: u64,
        url: &Url,
        mut addrs: Vec<SocketAddr>,
    ) -> Result<reqwest::Client, Failure> {
        addrs.sort();
        addrs.dedup();
        let key: ClientKey = (
            partition.to_owned(),
            url.host_str().unwrap_or_default().to_owned(),
            url.port_or_known_default().unwrap_or(0),
            addrs,
        );
        let pooled = self
            .current(partition, generation)
            .and_then(|_state| lock(&self.clients).get(&key));
        if let Some(client) = pooled {
            return Ok(client);
        }
        // Built with no lock held; the partition is checked again before the
        // client is pooled, with the state lock held across the insert so an
        // `end_partition` cannot slip in between.
        let client = self.build_client(url, &key.3).ok_or(Failure::Unavailable)?;
        if let Some(_state) = self.current(partition, generation) {
            let mut clients = lock(&self.clients);
            if let Some(raced) = clients.get(&key) {
                return Ok(raced);
            }
            clients.insert(key, client.clone());
        }
        Ok(client)
    }

    async fn follow(
        &self,
        partition: &str,
        generation: u64,
        raw: &str,
        want: Want,
        deadline: Duration,
        reservation: &mut Reservation<'_>,
    ) -> Result<Fetched, Failure> {
        let started = Instant::now();
        let mut url = vet_url(&self.policy, raw)?;
        let mut hops = 0;
        loop {
            let addrs = vet_addrs(&self.policy, &url).await?;
            let client = self.client_for(partition, generation, &url, addrs)?;
            let accept = match want {
                Want::Page => "text/html, application/json;q=0.9",
                Want::Image => "image/*",
            };
            let mut resp = client
                .get(url.clone())
                .header(reqwest::header::ACCEPT, accept)
                .timeout(deadline.saturating_sub(started.elapsed()))
                .send()
                .await
                .map_err(|_| Failure::Unavailable)?;

            let status = resp.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hops >= MAX_REDIRECTS {
                    return Err(Failure::TooManyRedirects);
                }
                hops += 1;
                let location = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Failure::Unavailable)?;
                let next = url
                    .join(location)
                    .map_err(|_| Failure::BlockedDestination)?;
                // The whole check again: a downgrade to http fails the scheme
                // rule, a private target fails the classifier.
                url = vet_url(&self.policy, next.as_str())?;
                continue;
            }
            if !resp.status().is_success() {
                return Err(Failure::Unavailable);
            }

            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| {
                    v.split(';')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase()
                })
                .unwrap_or_default();
            let (cap, truncate) = match want {
                Want::Page if content_type == "text/html" => (self.limits.html_bytes, true),
                Want::Page if is_json(&content_type) => (self.limits.json_bytes, false),
                Want::Image if IMAGE_TYPES.contains(&content_type.as_str()) => {
                    (self.limits.image_bytes, false)
                }
                _ => return Err(Failure::WrongType),
            };
            // A declared length is a hint, not a limit (the read below is),
            // but a body that announces itself too large is refused unread.
            if !truncate
                && resp
                    .content_length()
                    .is_some_and(|n| n > u64::try_from(cap).unwrap_or(u64::MAX))
            {
                return Err(Failure::Oversized);
            }

            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|_| Failure::Unavailable)? {
                let room = cap.saturating_sub(body.len());
                let take = if chunk.len() > room {
                    if !truncate {
                        return Err(Failure::Oversized);
                    }
                    room
                } else {
                    chunk.len()
                };
                if !reservation.grow(take) {
                    return Err(Failure::Oversized);
                }
                body.extend_from_slice(chunk.get(..take).unwrap_or_default());
                if truncate && body.len() >= cap {
                    break;
                }
            }

            if want == Want::Image && sniff_image(&body) != Some(content_type.as_str()) {
                // The declared type is only a claim: the bytes have to agree.
                return Err(Failure::WrongType);
            }
            // The cache and the caller account for `len`; keep the
            // allocation to it.
            body.shrink_to_fit();
            return Ok(Fetched {
                body,
                content_type,
                url,
            });
        }
    }
}

fn is_json(content_type: &str) -> bool {
    content_type == "application/json" || content_type.ends_with("+json")
}

/// The raster type `bytes` actually is, by signature.
fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    let at = |range: std::ops::Range<usize>| bytes.get(range);
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if at(0..4) == Some(b"RIFF") && at(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if at(4..8) == Some(b"ftyp") && matches!(at(8..12), Some(b"avif" | b"avis")) {
        Some("image/avif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

// --- Parsing (the caller never sees a body) --------------------------------------

/// Reduce a fetched page to its preview: Open Graph for HTML, the title for
/// an oEmbed document. Any other JSON is not a preview.
fn reduce_page(fetched: &Fetched) -> Result<PreviewData, Failure> {
    if is_json(&fetched.content_type) {
        return parse_oembed(&fetched.body).ok_or(Failure::WrongType);
    }
    let html = String::from_utf8_lossy(&fetched.body);
    let tags = parse_og_tags(&html);
    // Resolved against the page, then vetted like any other destination: the
    // image is fetched later, by handle, under the same policy.
    let image_url = tags
        .image
        .as_deref()
        .filter(|s| !s.is_empty())
        .and_then(|s| fetched.url.join(s).ok())
        .map(String::from)
        .filter(|u| u.len() <= MAX_URL_BYTES);
    Ok(PreviewData {
        title: tags.title,
        description: tags.description,
        site_name: tags.site_name,
        image_url,
        image_width: tags.image_width,
        image_height: tags.image_height,
    })
}

/// The title of an oEmbed document (a JSON object with `type` and
/// `version`).
fn parse_oembed(body: &[u8]) -> Option<PreviewData> {
    let doc: serde_json::Value = serde_json::from_slice(body).ok()?;
    let obj = doc.as_object()?;
    if !obj.contains_key("type") || !obj.contains_key("version") {
        return None;
    }
    Some(PreviewData {
        title: obj
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(cap_text),
        ..PreviewData::default()
    })
}

/// Longest string any preview field carries out of the broker.
const MAX_FIELD_CHARS: usize = 1024;

fn cap_text(s: &str) -> String {
    s.chars().take(MAX_FIELD_CHARS).collect()
}

/// Open Graph fields, as the current client's old `parseOgTags` read them.
#[derive(Debug, Default, PartialEq)]
struct OgTags {
    title: Option<String>,
    description: Option<String>,
    image: Option<String>,
    site_name: Option<String>,
    image_width: Option<u32>,
    image_height: Option<u32>,
}

/// Open Graph tags on html5ever's spec tokenizer rather than a regex: linear
/// time on hostile input, and meta-like text inside comments, scripts and
/// styles is not a tag.
///
/// Precedence:
/// - For each name in order, the FIRST `meta[property=name]` in document
///   order wins, else the first `meta[name=name]`. An element that matches
///   but has no `content` attribute yields nothing and the next name is
///   tried; an empty `content` is an empty string, not absent.
/// - title = og:title, else the first `<title>`'s text, trimmed.
/// - description = og:description, else description.
fn parse_og_tags(html: &str) -> OgTags {
    use std::cell::RefCell;

    use html5ever::tendril::StrTendril;
    use html5ever::tokenizer::states::RawKind;
    use html5ever::tokenizer::{
        BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
    };

    #[derive(Default)]
    struct TagState {
        by_property: HashMap<String, Option<String>>,
        by_name: HashMap<String, Option<String>>,
        title: Option<String>,
        in_first_title: bool,
    }
    struct Sink(RefCell<TagState>);

    impl TokenSink for Sink {
        type Handle = ();
        fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
            let mut s = self.0.borrow_mut();
            match token {
                Token::TagToken(tag) if tag.kind == TagKind::StartTag => match &*tag.name {
                    "meta" => {
                        let attr = |n: &str| {
                            tag.attrs
                                .iter()
                                .find(|a| &*a.name.local == n)
                                .map(|a| a.value.to_string())
                        };
                        let content = attr("content");
                        if let Some(p) = attr("property") {
                            s.by_property.entry(p).or_insert_with(|| content.clone());
                        }
                        if let Some(n) = attr("name") {
                            s.by_name.entry(n).or_insert(content);
                        }
                    }
                    "title" => {
                        if s.title.is_none() {
                            s.title = Some(String::new());
                            s.in_first_title = true;
                        }
                        return TokenSinkResult::RawData(RawKind::Rcdata);
                    }
                    "textarea" => return TokenSinkResult::RawData(RawKind::Rcdata),
                    "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" => {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    }
                    "plaintext" => return TokenSinkResult::Plaintext,
                    _ => {}
                },
                Token::TagToken(tag) if &*tag.name == "title" => s.in_first_title = false,
                Token::CharacterTokens(text) if s.in_first_title => {
                    if let Some(t) = s.title.as_mut() {
                        t.push_str(&text);
                    }
                }
                _ => {}
            }
            TokenSinkResult::Continue
        }
    }

    let tokenizer = Tokenizer::new(
        Sink(RefCell::new(TagState::default())),
        TokenizerOpts::default(),
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let state = tokenizer.sink.0.into_inner();

    let meta = |names: &[&str]| -> Option<String> {
        names.iter().find_map(|n| {
            state
                .by_property
                .get(*n)
                .or_else(|| state.by_name.get(*n))
                .cloned()
                .flatten()
        })
    };
    let dimension = |n: &str| meta(&[n]).and_then(|v| v.trim().parse::<u32>().ok());
    OgTags {
        title: meta(&["og:title"])
            .or_else(|| state.title.as_deref().map(|t| t.trim().to_owned()))
            .map(|t| cap_text(&t)),
        description: meta(&["og:description", "description"]).map(|t| cap_text(&t)),
        image: meta(&["og:image"]),
        site_name: meta(&["og:site_name"]).map(|t| cap_text(&t)),
        image_width: dimension("og:image:width"),
        image_height: dimension("og:image:height"),
    }
}

#[cfg(test)]
mod tests;
