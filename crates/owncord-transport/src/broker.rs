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
//! The public server list comes through here too ([`Broker::server_list`]), by
//! the same rules but outside every partition: no server is told of it.
//!
//! The server's own files are NOT fetched here: they go through the pinned
//! [`crate::Transport`]. The two paths have opposite trust models, and there
//! is deliberately no "is this the server?" branch in the broker.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rustls::RootCertStore;
use tokio::sync::Semaphore;

use crate::web_pki::web_pki_roots;

mod cache;
mod clients;
mod destination;
mod fetch;
mod handles;
mod page;
mod server_list;
mod unused;

#[cfg(fuzzing)]
pub use page::fuzz_page;

use cache::{ByteBudget, ByteCache, Cached};
use clients::Clients;
use destination::Policy;
use fetch::{Got, Want};
use handles::{Handles, Live, MAX_URL_BYTES, State};
pub use handles::{ImageHandle, ImageRef};
use page::reduce_page;
pub use server_list::{ListedRow, parse_server_list};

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
    /// A server list larger than this is refused.
    list_bytes: usize,
    /// Bytes all in-flight fetches may hold at once (the aggregate
    /// cross-caller budget).
    in_flight_bytes: usize,
    /// Bytes the result cache may hold across all partitions (byte-weighted
    /// LRU); images also go once unused for a while (`unused.rs`).
    cache_bytes: usize,
    page_deadline: Duration,
    image_deadline: Duration,
    list_deadline: Duration,
}

impl Limits {
    const PRODUCTION: Limits = Limits {
        html_bytes: 50_000,
        json_bytes: 64 * 1024,
        image_bytes: 16 * 1024 * 1024,
        list_bytes: 1_000_000,
        in_flight_bytes: 64 * 1024 * 1024,
        cache_bytes: 24 * 1024 * 1024,
        page_deadline: Duration::from_secs(5),
        image_deadline: Duration::from_secs(15),
        list_deadline: Duration::from_secs(15),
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
    state: Arc<Mutex<State>>,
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
            state: Arc::new(Mutex::new(State {
                next_generation: 0,
                next_handle: 0,
                live: HashMap::new(),
                cache: ByteCache::new(limits.cache_bytes),
                sweeping: false,
            })),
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
        self.keep_image(partition, generation, &key, &bytes);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
