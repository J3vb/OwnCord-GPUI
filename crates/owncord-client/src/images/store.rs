//! `ImageStore`: fetches pictures from a session's server, or from another
//! site through the external-content broker (D-210), decodes them off the
//! async threads and keeps them in a byte-weighted memory cache (D-18,
//! section 8 "Images").
//!
//! - One load per key at a time; a failed key stays failed until
//!   [`ImageStore::retry`].
//! - At most 6 fetches per session and 16 in all; decodes run on blocking
//!   threads, a few at a time, with a time budget (IMG-4).
//! - Ending a session drops its entries and cancels its loads; a load that
//!   finishes after that is thrown away.
//! - The store never sees GPUI: the app passes `prepare`, which turns a
//!   decoded image into what it draws (`Arc<RenderImage>`), so the cache
//!   holds one copy of the pixels.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_persist::BlobCache;
use owncord_proto::SessionId;
use owncord_proto::payloads::ImageHash;
use owncord_transport::{Failure, MediaReply, TransportError};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};
use tokio_util::sync::CancellationToken;

use super::decode::{
    DecodeFailure, DecodedImage, Fit, MAX_FRAME_PIXELS, MAX_INPUT_BYTES, Shape, animate_with,
    decode_with, frame_pixels,
};
use super::previews::SitePreview;

/// A boxed future, for the fetch seam.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The sizes a profile picture is kept in: the server makes a small still
/// of 128 and one of 256 pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AvatarSize {
    /// 128 pixels, for rows and lists.
    Small,
    /// 256 pixels, for cards.
    Large,
    /// The file as it was uploaded, which may move.
    Original,
}

impl AvatarSize {
    /// The still to ask for to fill a square of `side` physical pixels.
    pub fn for_side(side: u32) -> Self {
        if side <= 128 {
            Self::Small
        } else {
            Self::Large
        }
    }
}

/// Where a picture comes from. Paths are built here from validated parts,
/// never taken from the server (TLS-8).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ImageSource {
    /// An attachment: the server's bounded preview when `thumb`, else the
    /// file itself.
    Attachment {
        /// The file id.
        id: Arc<str>,
        /// Ask for `/thumb`.
        thumb: bool,
    },
    /// A person's or a group's picture stored on the server; it fills its
    /// box, cut to the box's shape. A new one gets a new id.
    Avatar {
        /// The file id.
        id: Arc<str>,
        /// Which size of it.
        size: AvatarSize,
    },
    /// A link card's thumbnail.
    LinkCard(ImageHash),
    /// A custom sticker of the server, by id. Its image never changes: a new
    /// one gets a new id.
    Sticker(i64),
    /// One of the server's own emoji, by id.
    Emoji(i64),
    /// An image on another site, fetched through the external-content
    /// broker; never kept on disk.
    External(Arc<str>),
    /// The picture of the page at this URL's preview (D-211): the broker
    /// names it by a handle of the session's partition, which the fetch
    /// asks for again, so the key never holds one; never kept on disk.
    PreviewImage(Arc<str>),
}

impl ImageSource {
    /// An attachment source; `None` unless `id` is 1 to 64 of
    /// `[A-Za-z0-9_-]` (the server's ids are UUIDs).
    pub fn attachment(id: &str, thumb: bool) -> Option<Self> {
        valid_file_id(id).then(|| Self::Attachment {
            id: Arc::from(id),
            thumb,
        })
    }

    /// The profile picture with file id `id`; `None` as for
    /// [`ImageSource::attachment`].
    pub fn avatar(id: &str, size: AvatarSize) -> Option<Self> {
        valid_file_id(id).then(|| Self::Avatar {
            id: Arc::from(id),
            size,
        })
    }

    /// How it goes into its box.
    fn shape(&self) -> Shape {
        match self {
            Self::Avatar { .. } => Shape::Cover,
            _ => Shape::Whole,
        }
    }

    /// A sticker's image; `None` unless `id` is positive.
    pub fn sticker(id: i64) -> Option<Self> {
        (id > 0).then_some(Self::Sticker(id))
    }

    /// An image on another site; `None` unless `url` is `https` and at most
    /// [`MAX_EXTERNAL_URL_BYTES`] long (the broker checks the rest).
    pub fn external(url: &str) -> Option<Self> {
        (url.len() <= MAX_EXTERNAL_URL_BYTES && url.starts_with("https://"))
            .then(|| Self::External(Arc::from(url)))
    }

    /// The picture of the preview of the page at `url`, under the same
    /// checks as [`ImageSource::external`].
    pub fn preview_image(url: &str) -> Option<Self> {
        Self::external(url).map(|_| Self::PreviewImage(Arc::from(url)))
    }

    /// Whether it comes from another site, through the broker.
    pub fn is_external(&self) -> bool {
        matches!(self, Self::External(_) | Self::PreviewImage(_))
    }

    /// Whether it belongs to a message, not to a person or the server.
    fn of_one_message(&self) -> bool {
        match self {
            Self::Attachment { .. }
            | Self::LinkCard(_)
            | Self::External(_)
            | Self::PreviewImage(_) => true,
            Self::Avatar { .. } | Self::Sticker(_) | Self::Emoji(_) => false,
        }
    }

    /// The name of its bytes in the account's blob cache; `None` for an
    /// image from another site, which stays in memory. Attachment ids are
    /// hashed, so ids that differ only in case stay apart on file systems
    /// that ignore case.
    pub fn blob_key(&self) -> Option<String> {
        match self {
            Self::Attachment { id, thumb } => {
                let kind = if *thumb { 't' } else { 'f' };
                Some(format!(
                    "{kind}-{}",
                    owncord_crypto::sha256_hex(id.as_bytes())
                ))
            }
            Self::Avatar { id, size } => {
                let kind = match size {
                    AvatarSize::Small => "a128",
                    AvatarSize::Large => "a256",
                    AvatarSize::Original => "f",
                };
                Some(format!(
                    "{kind}-{}",
                    owncord_crypto::sha256_hex(id.as_bytes())
                ))
            }
            Self::LinkCard(hash) => Some(format!("l-{}", hash.as_str())),
            Self::Sticker(id) => Some(format!("s-{id}")),
            Self::Emoji(id) => Some(format!("e-{id}")),
            Self::External(_) | Self::PreviewImage(_) => None,
        }
    }

    /// The server-relative path; `None` for an image from another site.
    pub fn path(&self) -> Option<String> {
        match self {
            Self::Attachment { id, thumb: true } => Some(format!("/api/v1/files/{id}/thumb")),
            Self::Attachment { id, thumb: false } => Some(format!("/api/v1/files/{id}")),
            Self::Avatar { id, size } => Some(match size {
                AvatarSize::Small => format!("/api/v1/files/{id}/thumb?size=128"),
                AvatarSize::Large => format!("/api/v1/files/{id}/thumb?size=256"),
                AvatarSize::Original => format!("/api/v1/files/{id}"),
            }),
            Self::LinkCard(hash) => Some(format!("/api/v1/link-previews/images/{}", hash.as_str())),
            Self::Sticker(id) => Some(format!("/api/v1/stickers/{id}/image")),
            Self::Emoji(id) => Some(format!("/api/v1/emoji/{id}/image")),
            Self::External(_) | Self::PreviewImage(_) => None,
        }
    }
}

fn valid_file_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The blob key of a still whose original moves: the mark the server sent
/// with it is part of the name.
fn moving_key(key: &str) -> String {
    format!("m{key}")
}

/// The longest URL an external image source takes (the broker's own cap).
pub const MAX_EXTERNAL_URL_BYTES: usize = 2048;

/// One cached picture: a session's source decoded for a box size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageKey {
    /// The sign-in it is fetched with.
    pub session: SessionId,
    /// What it shows.
    pub source: ImageSource,
    /// The box it is decoded for.
    pub fit: Fit,
}

/// Why a picture is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFailure {
    /// The server did not deliver it (gone, refused, network).
    Unavailable,
    /// The server says it no longer has this sticker; a reconnect does not
    /// ask again.
    Missing,
    /// It arrived but did not decode.
    Decode(DecodeFailure),
    /// Decoding ran over its time budget.
    TimedOut,
    /// The external-content broker refused it (a blocked destination, too
    /// many redirects, too large, or not an image); only
    /// [`ImageStore::retry`] tries again.
    Refused,
}

/// A picture's state for a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageState<P> {
    /// Being fetched or decoded; reserve its box.
    Loading,
    /// Ready to draw.
    Ready(P),
    /// Show the failed placeholder (with Retry).
    Failed(ImageFailure),
}

/// The fetch seam: the client fetches with the session's transport and
/// bearer, as an automatic image load (label extension, section TLS-8).
pub trait MediaFetch: Send + Sync + 'static {
    /// `GET` `path` from `session`'s server, at most `cap` bytes.
    fn fetch(
        &self,
        session: SessionId,
        path: String,
        cap: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>>;

    /// The account's picture cache on disk, if it keeps one.
    fn blobs(&self, _session: SessionId) -> Option<Arc<BlobCache>> {
        None
    }

    /// The bytes of the image at `url` on another site, through the
    /// external-content broker in `session`'s partition. The caller has the
    /// user's consent (UI-21).
    fn external(
        &self,
        _session: SessionId,
        _url: Arc<str>,
    ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        Box::pin(async { Err(Failure::Unavailable) })
    }

    /// Whether the user lets content from `url` on another site load for
    /// `session`'s server; asked before [`MediaFetch::external`] by what
    /// shows without a Load button.
    fn external_allowed(&self, _session: SessionId, _url: &str) -> bool {
        false
    }

    /// The preview of the page at `url` on another site, through the broker
    /// in `session`'s partition. The caller has the user's consent (UI-21).
    fn preview(
        &self,
        _session: SessionId,
        _url: Arc<str>,
    ) -> BoxFuture<'_, Result<SitePreview, Failure>> {
        Box::pin(async { Err(Failure::Unavailable) })
    }

    /// The bytes of the picture of the page at `url`'s preview, through
    /// the broker in `session`'s partition; [`Failure::WrongType`] when the
    /// page names none.
    fn preview_image(
        &self,
        _session: SessionId,
        _url: Arc<str>,
    ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        Box::pin(async { Err(Failure::Unavailable) })
    }

    /// Drops everything the broker holds for the live sessions, and what a
    /// fetch still running brings back: the user took the consent back.
    fn forget_external(&self) {}
}

/// The store's failure for a broker refusal: a network failure is retried
/// like the server's (on reconnect), a refusal only on Retry.
fn external_failure(f: Failure) -> ImageFailure {
    match f {
        Failure::Unavailable | Failure::ExpiredHandle => ImageFailure::Unavailable,
        Failure::BlockedDestination
        | Failure::TooManyRedirects
        | Failure::Oversized
        | Failure::WrongType => ImageFailure::Refused,
    }
}

/// Limits and budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageStoreConfig {
    /// Fetches at once for one session.
    pub per_session: usize,
    /// Fetches at once in all; a fetched body keeps its slot until it is
    /// decoded.
    pub global: usize,
    /// Fetches from other sites at once for one session, apart from
    /// `per_session`, so slow sites never hold the server's slots.
    pub external_per_session: usize,
    /// Fetches from other sites at once in all, apart from `global`.
    pub external_global: usize,
    /// Decodes at once.
    pub decoders: usize,
    /// Animations played at once; one more waits, showing its still.
    pub animations: usize,
    /// The frame pixels of the animations played at once, together: one
    /// holds a few frames of its file's full size, whatever size it shows
    /// at. An animation that does not fit waits, showing its still.
    pub animation_pixels: u32,
    /// Memory cache size in bytes.
    pub cache_bytes: u64,
    /// Time one decode may take before its result is dropped.
    pub decode_budget: Duration,
}

impl Default for ImageStoreConfig {
    fn default() -> Self {
        Self {
            per_session: 6,
            global: 16,
            external_per_session: 2,
            external_global: 6,
            decoders: std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)),
            animations: 16,
            animation_pixels: 2 * MAX_FRAME_PIXELS as u32,
            cache_bytes: 96 * 1024 * 1024,
            decode_budget: Duration::from_secs(5),
        }
    }
}

type Prepare<P> = dyn Fn(DecodedImage) -> P + Send + Sync;

#[derive(Clone)]
struct ByteWeight;

/// A picture in the memory cache.
#[derive(Clone)]
struct Kept<P> {
    picture: P,
    bytes: u64,
    /// The [`ImageStore::next_round`] in which it was last asked for.
    round: Arc<AtomicU64>,
}

impl<P> quick_cache::Weighter<ImageKey, Kept<P>> for ByteWeight {
    fn weight(&self, _key: &ImageKey, val: &Kept<P>) -> u64 {
        val.bytes.max(1)
    }
}

type Cache<P> = quick_cache::sync::Cache<ImageKey, Kept<P>, ByteWeight>;

#[derive(Default)]
struct State {
    loading: HashSet<ImageKey>,
    failed: HashMap<ImageKey, ImageFailure>,
    sessions: HashMap<SessionId, Live>,
    ended: HashSet<SessionId>,
}

impl State {
    /// The slots `key` is fetched with and what ends its loads.
    fn live(
        &mut self,
        key: &ImageKey,
        config: ImageStoreConfig,
    ) -> (Arc<Semaphore>, CancellationToken) {
        let live = self.sessions.entry(key.session).or_insert_with(|| {
            let cancel = CancellationToken::new();
            Live {
                permits: Arc::new(Semaphore::new(config.per_session.max(1))),
                external: Arc::new(Semaphore::new(config.external_per_session.max(1))),
                external_cancel: cancel.child_token(),
                cancel,
            }
        });
        if key.source.is_external() {
            (Arc::clone(&live.external), live.external_cancel.clone())
        } else {
            (Arc::clone(&live.permits), live.cancel.clone())
        }
    }
}

struct Live {
    permits: Arc<Semaphore>,
    /// The session's slots for images from other sites.
    external: Arc<Semaphore>,
    cancel: CancellationToken,
    /// Cancels the loads from other sites only; a child of `cancel`.
    external_cancel: CancellationToken,
}

struct Inner<P> {
    fetch: Arc<dyn MediaFetch>,
    prepare: Box<Prepare<P>>,
    config: ImageStoreConfig,
    cache: Cache<P>,
    /// Counted up by [`ImageStore::next_round`].
    round: AtomicU64,
    state: Mutex<State>,
    global: Arc<Semaphore>,
    external_global: Arc<Semaphore>,
    decoders: Arc<Semaphore>,
    animations: Arc<Semaphore>,
    animation_pixels: Arc<Semaphore>,
    ready: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
}

/// The image store. Cheap to clone.
pub struct ImageStore<P> {
    inner: Arc<Inner<P>>,
}

impl<P> Clone for ImageStore<P> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<P: Clone> fmt::Debug for ImageStore<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageStore")
            .field("cached", &self.inner.cache.len())
            .field("bytes", &self.inner.cache.weight())
            .finish_non_exhaustive()
    }
}

impl<P: Clone + Send + Sync + 'static> ImageStore<P> {
    /// A store that fetches through `fetch` and spawns on `runtime`.
    pub fn new(
        fetch: Arc<dyn MediaFetch>,
        prepare: impl Fn(DecodedImage) -> P + Send + Sync + 'static,
        config: ImageStoreConfig,
        runtime: tokio::runtime::Handle,
    ) -> Self {
        let items = usize::try_from(config.cache_bytes / (64 * 1024))
            .unwrap_or(usize::MAX)
            .max(16);
        // One shard: quick_cache refuses an entry heavier than its shard,
        // and sharding would split the budget into pieces smaller than one
        // full-size picture. The store's mutex serialises writes anyway.
        let options = quick_cache::OptionsBuilder::new()
            .shards(1)
            .estimated_items_capacity(items)
            .weight_capacity(config.cache_bytes.max(1))
            .build();
        let cache = match options {
            Ok(o) => Cache::with_options(
                o,
                ByteWeight,
                quick_cache::DefaultHashBuilder::default(),
                quick_cache::sync::DefaultLifecycle::default(),
            ),
            Err(_) => Cache::with_weighter(items, config.cache_bytes.max(1), ByteWeight),
        };
        Self {
            inner: Arc::new(Inner {
                fetch,
                prepare: Box::new(prepare),
                cache,
                round: AtomicU64::new(0),
                state: Mutex::new(State::default()),
                global: Arc::new(Semaphore::new(config.global.max(1))),
                external_global: Arc::new(Semaphore::new(config.external_global.max(1))),
                decoders: Arc::new(Semaphore::new(config.decoders.max(1))),
                animations: Arc::new(Semaphore::new(config.animations.max(1))),
                animation_pixels: Arc::new(Semaphore::new(config.animation_pixels.max(1) as usize)),
                ready: watch::channel(0).0,
                runtime,
                config,
            }),
        }
    }

    /// Counts up each time a picture became ready or failed: views that
    /// show `Loading` redraw on a change.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.ready.subscribe()
    }

    /// The picture's state; starts a load when it has none.
    pub fn get(&self, key: &ImageKey) -> ImageState<P> {
        if let Some(p) = self.inner.cached(key) {
            return ImageState::Ready(p);
        }
        if key.fit.width == 0 || key.fit.height == 0 {
            return ImageState::Failed(ImageFailure::Decode(DecodeFailure::TooLarge));
        }
        let mut st = self.inner.lock();
        if let Some(f) = st.failed.get(key) {
            return ImageState::Failed(*f);
        }
        // A load may have finished since the first look.
        if let Some(p) = self.inner.cached(key) {
            return ImageState::Ready(p);
        }
        if st.ended.contains(&key.session) {
            return ImageState::Failed(ImageFailure::Unavailable);
        }
        if !st.loading.insert(key.clone()) {
            return ImageState::Loading;
        }
        let (permits, cancel) = st.live(key, self.inner.config);
        drop(st);
        let inner = Arc::clone(&self.inner);
        let key = key.clone();
        self.inner.runtime.spawn(async move {
            // Clears the key from `loading` even if the task panics.
            let mut guard = Pending {
                inner: Arc::clone(&inner),
                key: Some(key.clone()),
                cancel: cancel.clone(),
            };
            let outcome = tokio::select! {
                () = cancel.cancelled() => return,
                o = inner.load(&key, permits) => o,
            };
            if let Some(key) = guard.key.take() {
                inner.finish(key, outcome, &cancel);
            }
        });
        ImageState::Loading
    }

    /// The picture if it is decoded and cached; starts nothing.
    pub fn peek(&self, key: &ImageKey) -> Option<P> {
        let kept = self.inner.cache.peek(key)?;
        self.inner.stamp(&kept);
        Some(kept.picture)
    }

    /// Plays the animation of `key` over and over from its first frame, until
    /// the [`Animation`] is dropped or the session ends. The bytes come from
    /// the disk cache or are fetched again; the frames are decoded as they
    /// are taken, a few ahead, and are not cached.
    pub fn play(&self, key: &ImageKey) -> Animation<P> {
        let (tx, rx) = mpsc::channel(FRAMES_AHEAD);
        let mut st = self.inner.lock();
        if st.ended.contains(&key.session) {
            return Animation { frames: rx };
        }
        let (permits, cancel) = st.live(key, self.inner.config);
        drop(st);
        let inner = Arc::clone(&self.inner);
        let key = key.clone();
        self.inner.runtime.spawn(async move {
            let load = async {
                let slot = Arc::clone(&inner.animations).acquire_owned().await.ok()?;
                let bytes = inner.bytes(&key, permits).await.ok()?.bytes;
                let share = inner.animation_share(Arc::clone(&bytes)).await?;
                Some(((slot, share), bytes))
            };
            let loaded = tokio::select! {
                () = cancel.cancelled() => None,
                () = tx.closed() => None,
                l = load => l,
            };
            let Some((slots, bytes)) = loaded else {
                return;
            };
            // Waits on the channel most of the time, so it takes a thread of
            // its own: neither a decoder slot nor one of the runtime's
            // threads, whose shutdown would wait for it.
            let play = move || {
                let _slots = slots;
                loop {
                    let round =
                        animate_with(&bytes, key.fit, key.source.shape(), |frame, shown| {
                            !cancel.is_cancelled()
                                && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    (inner.prepare)(frame)
                                }))
                                .is_ok_and(|p| tx.blocking_send((p, shown)).is_ok())
                        });
                    if tx.is_closed() || cancel.is_cancelled() || !matches!(round, Ok(2..)) {
                        return;
                    }
                }
            };
            // Without a thread the animation ends and its still stays.
            let _ = std::thread::Builder::new()
                .name("animation".into())
                .spawn(play);
        });
        Animation { frames: rx }
    }

    /// Forgets a failure so the next [`get`](Self::get) tries again.
    pub fn retry(&self, key: &ImageKey) {
        self.inner.lock().failed.remove(key);
        self.inner.tick();
    }

    /// Forgets `session`'s fetch failures (not decode failures), so its
    /// pictures load again: call when the session reconnects.
    pub fn retry_unavailable(&self, session: SessionId) {
        self.inner
            .lock()
            .failed
            .retain(|k, f| k.session != session || *f != ImageFailure::Unavailable);
        self.inner.tick();
    }

    /// Drops everything of `session` and cancels its loads (sign-out,
    /// forget, session replaced). Its keys never load again.
    pub fn end_session(&self, session: SessionId) {
        let mut st = self.inner.lock();
        st.ended.insert(session);
        if let Some(live) = st.sessions.remove(&session) {
            live.cancel.cancel();
        }
        st.failed.retain(|k, _| k.session != session);
        st.loading.retain(|k| k.session != session);
        drop(st);
        self.inner.cache.retain(|k, _| k.session != session);
    }

    /// Drops every picture from another site and cancels their loads: the
    /// user took the consent back. They load again once asked for again.
    pub fn forget_external(&self) {
        let mut st = self.inner.lock();
        for live in st.sessions.values_mut() {
            live.external_cancel.cancel();
            live.external_cancel = live.cancel.child_token();
        }
        st.failed.retain(|k, _| !k.source.is_external());
        st.loading.retain(|k| !k.source.is_external());
        // Under the lock: a load that finished before the cancel has put its
        // picture in already, and one after it puts in nothing.
        self.inner.cache.retain(|k, _| !k.source.is_external());
        drop(st);
        self.inner.tick();
    }

    /// Starts a new round: from here on the store notes which pictures are
    /// still asked for.
    pub fn next_round(&self) {
        self.inner.round.fetch_add(1, Ordering::Relaxed);
    }

    /// Lets go of the pictures in messages that nobody asked for since the
    /// last [`next_round`](Self::next_round). Pictures of people, emoji and
    /// stickers stay: they are small and come back in every channel.
    pub fn forget_unasked(&self) {
        let round = self.inner.round.load(Ordering::Relaxed);
        self.inner.cache.retain(|k, kept| {
            !k.source.of_one_message() || kept.round.load(Ordering::Relaxed) >= round
        });
    }

    /// Sets the memory budget (halved under memory pressure or when
    /// minimised, restored after).
    pub fn set_cache_bytes(&self, bytes: u64) {
        self.inner.cache.set_capacity(bytes.max(1));
    }

    /// Bytes held by the memory cache.
    pub fn cached_bytes(&self) -> u64 {
        self.inner.cache.weight()
    }
}

impl<P: Clone + Send + Sync + 'static> Inner<P> {
    /// The picture of `key` if it is in memory.
    fn cached(&self, key: &ImageKey) -> Option<P> {
        let kept = self.cache.get(key)?;
        self.stamp(&kept);
        Some(kept.picture)
    }

    /// Notes that `kept` is asked for in this round.
    fn stamp(&self, kept: &Kept<P>) {
        kept.round
            .store(self.round.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn load(
        &self,
        key: &ImageKey,
        permits: Arc<Semaphore>,
    ) -> Result<(P, u64), ImageFailure> {
        let Loaded {
            bytes,
            all,
            blobs,
            from_disk,
            moves,
        } = self.bytes(key, permits).await?;
        let decoder = Arc::clone(&self.decoders)
            .acquire_owned()
            .await
            .map_err(|_| ImageFailure::Unavailable)?;
        let (fit, shape) = (key.fit, key.source.shape());
        // The decoder permit lives as long as the decode itself: a decode
        // that ran over its budget keeps its slot until it really ends.
        let job = tokio::task::spawn_blocking(move || {
            let decoded = decode_with(&bytes, Some(fit), shape);
            drop(decoder);
            (decoded, bytes, all)
        });
        let (decoded, bytes, all) = tokio::time::timeout(self.config.decode_budget, job)
            .await
            .map_err(|_| ImageFailure::TimedOut)?
            .map_err(|_| ImageFailure::Decode(DecodeFailure::Corrupt))?;
        // The disk write runs on its own, outside the decode budget: only
        // bytes that decoded are kept, and a disk copy that no longer decodes
        // is dropped and counts as a fetch failure, so a retry fetches it.
        if let Some((b, blob_key)) = blobs {
            match (&decoded, from_disk) {
                (Ok(_), false) => {
                    drop(tokio::task::spawn_blocking(move || {
                        let _ = b.put(&blob_key, &bytes);
                        drop(all);
                    }));
                }
                (Err(_), true) => {
                    drop(tokio::task::spawn_blocking(move || b.remove(&blob_key)));
                }
                _ => {}
            }
        }
        let mut decoded = decoded.map_err(|e| {
            if from_disk {
                ImageFailure::Unavailable
            } else {
                ImageFailure::Decode(e)
            }
        })?;
        decoded.animated |= moves;
        let weight = u64::try_from(decoded.byte_size()).unwrap_or(u64::MAX);
        let prepared =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.prepare)(decoded)))
                .map_err(|_| ImageFailure::Decode(DecodeFailure::Corrupt))?;
        Ok((prepared, weight))
    }

    /// The share of the animation budget `bytes` plays under, sized by the
    /// frames its header declares.
    async fn animation_share(&self, bytes: Arc<Vec<u8>>) -> Option<OwnedSemaphorePermit> {
        let pixels = tokio::task::spawn_blocking(move || frame_pixels(&bytes))
            .await
            .ok()??;
        let most = u64::from(self.config.animation_pixels.max(1));
        let share = u32::try_from(pixels.clamp(1, most)).ok()?;
        Arc::clone(&self.animation_pixels)
            .acquire_many_owned(share)
            .await
            .ok()
    }

    /// The bytes of `key`: from the disk cache, else fetched.
    async fn bytes(&self, key: &ImageKey, permits: Arc<Semaphore>) -> Result<Loaded, ImageFailure> {
        // Bytes in hand keep their global slot until they are decoded and,
        // when fetched, written to disk, so the bodies held at once stay
        // within the global limit however slow the decoders or the disk are;
        // the session's own slot frees once the bytes are in. The session
        // slot comes first, so a load waiting on it holds no global slot.
        // Images from other sites count against slots of their own, so a
        // stalling site never keeps the server's pictures waiting.
        let mine = permits
            .acquire_owned()
            .await
            .map_err(|_| ImageFailure::Unavailable)?;
        let global = if key.source.is_external() {
            &self.external_global
        } else {
            &self.global
        };
        let all = Arc::clone(global)
            .acquire_owned()
            .await
            .map_err(|_| ImageFailure::Unavailable)?;
        let blobs = key
            .source
            .blob_key()
            .and_then(|k| Some((self.fetch.blobs(key.session)?, k)));
        let still = matches!(
            &key.source,
            ImageSource::Avatar { size, .. } if *size != AvatarSize::Original
        );
        let cached = match &blobs {
            Some((b, k)) => {
                let (b, k) = (Arc::clone(b), k.clone());
                tokio::task::spawn_blocking(move || {
                    b.get(&k).map(|bytes| (bytes, false)).or_else(|| {
                        let bytes = still.then(|| b.get(&moving_key(&k))).flatten()?;
                        Some((bytes, true))
                    })
                })
                .await
                .ok()
                .flatten()
            }
            None => None,
        };
        let from_disk = cached.is_some();
        let mut moves = cached.as_ref().is_some_and(|(_, m)| *m);
        let bytes = match (cached, &key.source) {
            (Some((bytes, _)), _) => Arc::new(bytes),
            (None, ImageSource::External(url)) => self
                .fetch
                .external(key.session, Arc::clone(url))
                .await
                .map_err(external_failure)?,
            (None, ImageSource::PreviewImage(url)) => self
                .fetch
                .preview_image(key.session, Arc::clone(url))
                .await
                .map_err(external_failure)?,
            (None, source) => {
                let cap = u64::try_from(MAX_INPUT_BYTES).unwrap_or(u64::MAX);
                let path = source.path().ok_or(ImageFailure::Unavailable)?;
                let mut reply = self.fetch.fetch(key.session, path, cap).await;
                // No small still of it: the file itself.
                if let (true, ImageSource::Avatar { id, .. }, Err(TransportError::Http { .. })) =
                    (still, source, &reply)
                {
                    let path = format!("/api/v1/files/{id}");
                    reply = self.fetch.fetch(key.session, path, cap).await;
                }
                let reply = reply.map_err(|e| match (e, source) {
                    (TransportError::Http { status: 404, .. }, ImageSource::Sticker(_)) => {
                        ImageFailure::Missing
                    }
                    (TransportError::BodyTooLarge { .. }, _) => {
                        ImageFailure::Decode(DecodeFailure::TooLarge)
                    }
                    _ => ImageFailure::Unavailable,
                })?;
                moves = reply.animated;
                Arc::new(reply.bytes)
            }
        };
        drop(mine);
        let blobs = blobs.map(|(b, k)| (b, if moves { moving_key(&k) } else { k }));
        Ok(Loaded {
            bytes,
            all,
            blobs,
            from_disk,
            moves,
        })
    }

    fn tick(&self) {
        self.ready.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Records a load's result, unless it was cancelled meanwhile: whoever
    /// cancelled it cleared its key, and a new load may hold that key now.
    fn finish(
        &self,
        key: ImageKey,
        outcome: Result<(P, u64), ImageFailure>,
        cancel: &CancellationToken,
    ) {
        let mut st = self.lock();
        if !cancel.is_cancelled() {
            st.loading.remove(&key);
            let failure = match outcome {
                Ok((picture, bytes)) => {
                    let round = Arc::new(AtomicU64::new(self.round.load(Ordering::Relaxed)));
                    self.cache.insert(
                        key.clone(),
                        Kept {
                            picture,
                            bytes,
                            round,
                        },
                    );
                    // Larger than the whole budget: refused by the cache.
                    // Failing it stops a redraw from loading it again.
                    (!self.cache.contains_key(&key))
                        .then_some(ImageFailure::Decode(DecodeFailure::TooLarge))
                }
                Err(f) => Some(f),
            };
            if let Some(f) = failure {
                if st.failed.len() >= MAX_FAILURES {
                    st.failed.clear();
                }
                st.failed.insert(key, f);
            }
        }
        drop(st);
        self.tick();
    }
}

/// The bytes of a picture and where they came from.
struct Loaded {
    bytes: Arc<Vec<u8>>,
    /// The global slot the bytes are held under.
    all: OwnedSemaphorePermit,
    /// Where the disk cache keeps them.
    blobs: Option<(Arc<BlobCache>, String)>,
    from_disk: bool,
    /// The server says the original of this still moves.
    moves: bool,
}

/// Frames decoded before they are taken.
const FRAMES_AHEAD: usize = 2;

/// An animation being played ([`ImageStore::play`]): dropping it stops the
/// decoding.
#[derive(Debug)]
pub struct Animation<P> {
    frames: mpsc::Receiver<(P, Duration)>,
}

impl<P> Animation<P> {
    /// The next frame and how long it shows; `None` when the animation cannot
    /// go on (its bytes did not come or are damaged, the session ended; the
    /// frames decoded ahead still come).
    pub async fn next(&mut self) -> Option<(P, Duration)> {
        self.frames.recv().await
    }
}

/// Most failures remembered; past it they are forgotten (and retried).
const MAX_FAILURES: usize = 4096;

/// A load in flight: dropped without finishing (a panic), it clears the
/// key from `loading` so it can load again. A cancelled load leaves the
/// key alone.
struct Pending<P: Clone + Send + Sync + 'static> {
    inner: Arc<Inner<P>>,
    key: Option<ImageKey>,
    cancel: CancellationToken,
}

impl<P: Clone + Send + Sync + 'static> Drop for Pending<P> {
    fn drop(&mut self) {
        if let Some(key) = self.key.take() {
            let mut st = self.inner.lock();
            if !self.cancel.is_cancelled() {
                st.loading.remove(&key);
            }
            drop(st);
            self.inner.tick();
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests;
