//! `ImageStore`: de-duplication, fetch limits, failures and retry, session
//! end racing a load, and the byte budget.

use std::sync::atomic::{AtomicUsize, Ordering};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use owncord_testutil::{until, until_and_stays};
use tokio::sync::Notify;

use super::super::decode::MAX_INPUT_BYTES;
use super::*;

mod avatars;
mod queue;

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = RgbaImage::from_pixel(w, h, Rgba([1, 2, 3, 255]));
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// A fake server: counts fetches and in-flight fetches, serves `body`, and
/// holds every fetch until `gate` is opened when `held`.
struct Fake {
    body: Mutex<Vec<u8>>,
    fail: Mutex<bool>,
    /// Marks every picture as the still of an animation.
    animated: Mutex<bool>,
    /// Refuses the small stills of profile pictures only.
    no_stills: Mutex<bool>,
    fetches: AtomicUsize,
    in_flight: AtomicUsize,
    most_in_flight: AtomicUsize,
    held: Mutex<bool>,
    gate: Notify,
    paths: Mutex<Vec<String>>,
    disk: Mutex<Option<Arc<BlobCache>>>,
    /// What the broker answers for an image from another site.
    refuse: Mutex<Option<Failure>>,
    /// Holds every fetch from another site until released.
    sites_held: Mutex<bool>,
    sites_gate: Notify,
    sites_in_flight: AtomicUsize,
}

impl Fake {
    fn new(body: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            body: Mutex::new(body),
            fail: Mutex::new(false),
            animated: Mutex::new(false),
            no_stills: Mutex::new(false),
            fetches: AtomicUsize::new(0),
            in_flight: AtomicUsize::new(0),
            most_in_flight: AtomicUsize::new(0),
            held: Mutex::new(false),
            gate: Notify::new(),
            paths: Mutex::default(),
            disk: Mutex::default(),
            refuse: Mutex::default(),
            sites_held: Mutex::new(false),
            sites_gate: Notify::new(),
            sites_in_flight: AtomicUsize::new(0),
        })
    }

    fn hold(&self) {
        *self.held.lock().unwrap() = true;
    }

    fn release(&self) {
        *self.held.lock().unwrap() = false;
        self.gate.notify_waiters();
    }

    async fn serve(&self, path: String) {
        self.paths.lock().unwrap().push(path);
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.most_in_flight.fetch_max(now, Ordering::SeqCst);
        loop {
            let wait = self.gate.notified();
            if !*self.held.lock().unwrap() {
                break;
            }
            wait.await;
        }
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

impl MediaFetch for Fake {
    fn fetch(
        &self,
        _session: SessionId,
        path: String,
        cap: u64,
    ) -> BoxFuture<'_, Result<MediaReply, TransportError>> {
        Box::pin(async move {
            let still = path.contains("/thumb?size=");
            self.serve(path).await;
            if *self.fail.lock().unwrap() || (still && *self.no_stills.lock().unwrap()) {
                return Err(TransportError::Http {
                    status: 404,
                    api_code: None,
                });
            }
            if self.body.lock().unwrap().len() as u64 > cap {
                return Err(TransportError::BodyTooLarge { cap });
            }
            Ok(MediaReply {
                bytes: self.body.lock().unwrap().clone(),
                content_type: None,
                animated: *self.animated.lock().unwrap(),
            })
        })
    }

    fn blobs(&self, _session: SessionId) -> Option<Arc<BlobCache>> {
        self.disk.lock().unwrap().clone()
    }

    fn external(
        &self,
        _session: SessionId,
        url: Arc<str>,
    ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        Box::pin(async move {
            self.sites_in_flight.fetch_add(1, Ordering::SeqCst);
            loop {
                let wait = self.sites_gate.notified();
                if !*self.sites_held.lock().unwrap() {
                    break;
                }
                wait.await;
            }
            self.sites_in_flight.fetch_sub(1, Ordering::SeqCst);
            self.serve(format!("external {url}")).await;
            let refuse = *self.refuse.lock().unwrap();
            match refuse {
                Some(f) => Err(f),
                None => Ok(Arc::new(self.body.lock().unwrap().clone())),
            }
        })
    }

    fn preview_image(
        &self,
        session: SessionId,
        url: Arc<str>,
    ) -> BoxFuture<'_, Result<Arc<Vec<u8>>, Failure>> {
        Box::pin(async move {
            self.external(session, Arc::from(format!("preview {url}")))
                .await
        })
    }
}

/// A blob cache in a fresh temp folder, removed on drop.
struct Disk {
    dir: std::path::PathBuf,
    cache: Arc<BlobCache>,
}

impl Disk {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("owncord-image-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Arc::new(BlobCache::open(dir.clone(), 64 * 1024 * 1024).unwrap());
        Self { dir, cache }
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn session(n: u64) -> SessionId {
    SessionId::new(n).unwrap()
}

fn key(s: u64, id: &str) -> ImageKey {
    ImageKey {
        session: session(s),
        source: ImageSource::attachment(id, true).unwrap(),
        fit: Fit {
            width: 64,
            height: 64,
        },
    }
}

/// Prepared value: the decoded size, so tests can see what was cached.
fn store(fake: &Arc<Fake>, config: ImageStoreConfig) -> ImageStore<(u32, u32)> {
    let fetch: Arc<dyn MediaFetch> = Arc::clone(fake) as Arc<dyn MediaFetch>;
    ImageStore::new(
        fetch,
        |d: DecodedImage| (d.width(), d.height()),
        config,
        tokio::runtime::Handle::current(),
    )
}

async fn settled<P: Clone + Send + Sync + 'static>(
    s: &ImageStore<P>,
    k: &ImageKey,
) -> ImageState<P> {
    let mut rx = s.subscribe();
    loop {
        match s.get(k) {
            ImageState::Loading => {
                tokio::time::timeout(Duration::from_secs(30), rx.changed())
                    .await
                    .unwrap()
                    .unwrap();
            }
            other => return other,
        }
    }
}

fn external(s: u64, url: &str) -> ImageKey {
    ImageKey {
        source: ImageSource::external(url).unwrap(),
        ..key(s, "unused")
    }
}

#[test]
fn sources_build_their_paths_from_checked_parts() {
    assert_eq!(
        key(1, "ab-12").source.path().as_deref(),
        Some("/api/v1/files/ab-12/thumb")
    );
    assert_eq!(
        ImageSource::attachment("ab", false)
            .unwrap()
            .path()
            .as_deref(),
        Some("/api/v1/files/ab")
    );
    let site = ImageSource::external("https://i.example.net/cat.png").unwrap();
    assert_eq!((site.path(), site.blob_key()), (None, None));
    let sticker = ImageSource::sticker(3).unwrap();
    assert_eq!(
        (sticker.path().as_deref(), sticker.blob_key().as_deref()),
        (Some("/api/v1/stickers/3/image"), Some("s-3"))
    );
    assert!(ImageSource::sticker(0).is_none() && ImageSource::sticker(-3).is_none());
    let long = format!("https://i.example.net/{}.png", "a".repeat(2048));
    for bad in ["http://i.example.net/cat.png", "file:///cat.png", &long] {
        assert!(ImageSource::external(bad).is_none(), "{bad}");
    }
    for bad in ["", "../x", "a/b", "a.png", "a?b", &"a".repeat(65)] {
        assert!(ImageSource::attachment(bad, true).is_none(), "{bad}");
    }
    let hash = ImageHash::parse(&"0f".repeat(32)).unwrap();
    assert_eq!(
        ImageSource::LinkCard(hash).path(),
        Some(format!("/api/v1/link-previews/images/{}", "0f".repeat(32)))
    );
    let emoji = ImageSource::Emoji(3);
    assert_eq!(emoji.path().as_deref(), Some("/api/v1/emoji/3/image"));
    assert_eq!(emoji.blob_key().as_deref(), Some("e-3"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_load_per_key_then_cached() {
    let fake = Fake::new(png(200, 100));
    fake.hold();
    let s = store(&fake, ImageStoreConfig::default());
    let k = key(1, "a");
    assert_eq!(s.get(&k), ImageState::Loading);
    assert_eq!(s.get(&k), ImageState::Loading);
    fake.release();
    assert_eq!(settled(&s, &k).await, ImageState::Ready((64, 32)));
    assert_eq!(s.get(&k), ImageState::Ready((64, 32)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    assert_eq!(fake.paths.lock().unwrap()[0], "/api/v1/files/a/thumb");
    assert_eq!(s.cached_bytes(), 64 * 32 * 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetches_stay_within_the_session_and_global_limits() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 3,
        global: 5,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    for i in 0..8 {
        s.get(&key(1, &format!("a{i}")));
        s.get(&key(2, &format!("b{i}")));
    }
    until_and_stays("the global cap", Duration::from_millis(50), || {
        fake.in_flight.load(Ordering::SeqCst) == 5
    })
    .await;
    fake.release();
    for i in 0..8 {
        assert!(matches!(
            settled(&s, &key(1, &format!("a{i}"))).await,
            ImageState::Ready(_)
        ));
        assert!(matches!(
            settled(&s, &key(2, &format!("b{i}"))).await,
            ImageState::Ready(_)
        ));
    }
    assert!(fake.most_in_flight.load(Ordering::SeqCst) <= 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_session_never_holds_more_than_its_share() {
    let fake = Fake::new(png(2, 2));
    fake.hold();
    let config = ImageStoreConfig {
        per_session: 3,
        global: 16,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    for i in 0..10 {
        s.get(&key(1, &format!("a{i}")));
    }
    until_and_stays("the cap of one session", Duration::from_millis(50), || {
        fake.in_flight.load(Ordering::SeqCst) == 3
    })
    .await;
    fake.release();
    for i in 0..10 {
        assert!(matches!(
            settled(&s, &key(1, &format!("a{i}"))).await,
            ImageState::Ready(_)
        ));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failures_stick_until_retry() {
    let fake = Fake::new(b"not an image".to_vec());
    let s = store(&fake, ImageStoreConfig::default());
    let k = key(1, "a");
    s.get(&k);
    assert_eq!(
        settled(&s, &k).await,
        ImageState::Failed(ImageFailure::Decode(DecodeFailure::Unsupported))
    );
    s.get(&k);
    assert_eq!(
        fake.fetches.load(Ordering::SeqCst),
        1,
        "no refetch while failed"
    );

    *fake.fail.lock().unwrap() = true;
    let k2 = key(1, "b");
    s.get(&k2);
    assert_eq!(
        settled(&s, &k2).await,
        ImageState::Failed(ImageFailure::Unavailable)
    );

    *fake.fail.lock().unwrap() = false;
    *fake.body.lock().unwrap() = png(4, 4);
    s.retry(&k);
    s.get(&k);
    assert_eq!(settled(&s, &k).await, ImageState::Ready((4, 4)));
}

/// Edge case 1: the session ends (sign-out) while its fetch is in flight:
/// the load is cancelled, nothing of it is cached, and its keys stay
/// unavailable; another session is untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_ending_mid_load_keeps_nothing() {
    let fake = Fake::new(png(2, 2));
    let s = store(&fake, ImageStoreConfig::default());
    let other = key(2, "b");
    s.get(&other);
    assert!(matches!(settled(&s, &other).await, ImageState::Ready(_)));

    fake.hold();
    let k = key(1, "a");
    s.get(&k);
    until("the fetch", || fake.in_flight.load(Ordering::SeqCst) == 1).await;
    s.end_session(session(1));
    fake.release();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.get(&k), ImageState::Failed(ImageFailure::Unavailable));
    assert_eq!(
        s.cached_bytes(),
        2 * 2 * 4,
        "only the other session's picture"
    );
    assert!(matches!(s.get(&other), ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
}

/// An image from another site comes through the broker, is decoded and
/// cached like the server's, and never touches the disk; a refusal stays
/// failed through a reconnect, a network failure does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_images_load_through_the_broker_and_stay_off_the_disk() {
    let fake = Fake::new(png(200, 100));
    let disk = Disk::new("external");
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let s = store(&fake, ImageStoreConfig::default());
    let k = external(1, "https://i.example.net/cat.png");
    assert_eq!(settled(&s, &k).await, ImageState::Ready((64, 32)));
    assert_eq!(
        fake.paths.lock().unwrap().as_slice(),
        ["external https://i.example.net/cat.png"]
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(disk.cache.used(), 0, "nothing from another site is kept");

    *fake.refuse.lock().unwrap() = Some(Failure::WrongType);
    let refused = external(1, "https://i.example.net/page.png");
    assert_eq!(
        settled(&s, &refused).await,
        ImageState::Failed(ImageFailure::Refused)
    );
    *fake.refuse.lock().unwrap() = Some(Failure::Unavailable);
    let down = external(1, "https://down.example.net/a.png");
    assert_eq!(
        settled(&s, &down).await,
        ImageState::Failed(ImageFailure::Unavailable)
    );
    *fake.refuse.lock().unwrap() = None;
    s.retry_unavailable(session(1));
    assert!(matches!(settled(&s, &down).await, ImageState::Ready(_)));
    assert_eq!(
        s.get(&refused),
        ImageState::Failed(ImageFailure::Refused),
        "a refusal waits for Retry"
    );
    s.retry(&refused);
    assert!(matches!(settled(&s, &refused).await, ImageState::Ready(_)));
}

/// A page preview's picture is fetched by the page's URL through the
/// broker, kept apart from the page's own image link, and never on disk.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preview_pictures_load_by_their_page() {
    let fake = Fake::new(png(200, 100));
    let disk = Disk::new("preview");
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let s = store(&fake, ImageStoreConfig::default());
    let page = "https://blog.example.org/a";
    let source = ImageSource::preview_image(page).unwrap();
    assert_eq!((source.path(), source.blob_key()), (None, None));
    assert!(source.is_external());
    assert_ne!(Some(source.clone()), ImageSource::external(page));
    assert!(ImageSource::preview_image("http://blog.example.org/a").is_none());
    let k = ImageKey {
        source,
        ..key(1, "unused")
    };
    assert_eq!(settled(&s, &k).await, ImageState::Ready((64, 32)));
    assert_eq!(
        fake.paths.lock().unwrap().as_slice(),
        ["external preview https://blog.example.org/a"]
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(disk.cache.used(), 0);
}

/// Sites that never answer hold only the slots for other sites: the
/// session's attachments still load, and at most two site fetches of one
/// session run at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stalled_sites_never_hold_the_servers_slots() {
    let fake = Fake::new(png(2, 2));
    *fake.sites_held.lock().unwrap() = true;
    let s = store(&fake, ImageStoreConfig::default());
    for i in 0..10 {
        s.get(&external(1, &format!("https://slow.example.net/{i}.png")));
    }
    until_and_stays("two sites at once", Duration::from_millis(50), || {
        fake.sites_in_flight.load(Ordering::SeqCst) == 2
    })
    .await;
    let attachment = key(1, "a");
    assert!(matches!(
        settled(&s, &attachment).await,
        ImageState::Ready(_)
    ));
    *fake.sites_held.lock().unwrap() = false;
    fake.sites_gate.notify_waiters();
    let last = external(1, "https://slow.example.net/9.png");
    assert!(matches!(settled(&s, &last).await, ImageState::Ready(_)));
}

/// Edge case 1 for content from other sites (D-210): the session ends while
/// its external image is still being fetched. The late bytes are thrown
/// away, nothing is cached under the ended session, and the next session's
/// own load of the same URL is a fresh fetch of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_ending_mid_external_load_leaves_nothing_for_the_next() {
    let fake = Fake::new(png(2, 2));
    let s = store(&fake, ImageStoreConfig::default());
    fake.hold();
    let url = "https://i.example.net/cat.png";
    let k = external(1, url);
    s.get(&k);
    until("the fetch", || fake.in_flight.load(Ordering::SeqCst) == 1).await;
    s.end_session(session(1));
    fake.release();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.get(&k), ImageState::Failed(ImageFailure::Unavailable));
    assert_eq!(s.cached_bytes(), 0, "the late result was dropped");
    let next = external(2, url);
    assert!(matches!(settled(&s, &next).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
}

/// Taking the consent back drops pictures from other sites, also one whose
/// bytes arrive later, and leaves the server's own; asked for again, they
/// load again with a fetch of their own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn forgetting_other_sites_drops_late_answers_and_keeps_the_servers() {
    let fake = Fake::new(png(2, 2));
    let s = store(&fake, ImageStoreConfig::default());
    let ours = key(1, "a");
    assert!(matches!(settled(&s, &ours).await, ImageState::Ready(_)));
    let shown = external(1, "https://i.example.net/shown.png");
    assert!(matches!(settled(&s, &shown).await, ImageState::Ready(_)));
    fake.hold();
    let late = external(1, "https://i.example.net/late.png");
    s.get(&late);
    until("the fetch", || fake.in_flight.load(Ordering::SeqCst) == 1).await;

    s.forget_external();
    // Asked for again while the first fetch still runs.
    assert_eq!(s.get(&late), ImageState::Loading);
    fake.release();
    assert!(matches!(settled(&s, &late).await, ImageState::Ready(_)));
    let fetches = fake.fetches.load(Ordering::SeqCst);
    assert_eq!(fetches, 4, "the cancelled fetch answered nobody");
    assert!(matches!(s.get(&ours), ImageState::Ready(_)));
    assert_eq!(s.get(&shown), ImageState::Loading, "fetched again");
}

/// Edge case 2: two views ask for the same picture while it loads, and the
/// cache is over budget: one fetch, and older pictures are evicted to stay
/// inside the byte budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cache_stays_inside_its_byte_budget() {
    let fake = Fake::new(png(64, 64));
    let config = ImageStoreConfig {
        cache_bytes: 3 * 64 * 64 * 4,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    for i in 0..10 {
        let k = key(1, &format!("a{i}"));
        s.get(&k);
        s.get(&k);
        assert!(matches!(settled(&s, &k).await, ImageState::Ready(_)));
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 10);
    assert!(s.cached_bytes() <= 3 * 64 * 64 * 4);
    s.set_cache_bytes(64 * 64 * 4);
    assert!(s.cached_bytes() <= 64 * 64 * 4);
}

/// Left behind: only what a view still asks for in the new round stays, and
/// what is small and shared. A forgotten picture is fetched again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pictures_nobody_asks_for_any_more_are_forgotten() {
    let fake = Fake::new(png(64, 64));
    let s = store(&fake, ImageStoreConfig::default());
    let (left, shown, moving) = (key(1, "left"), key(1, "shown"), key(1, "moving"));
    let person = ImageKey {
        source: ImageSource::avatar("person", AvatarSize::Small).unwrap(),
        ..key(1, "x")
    };
    for k in [&left, &shown, &moving, &person] {
        assert!(matches!(settled(&s, k).await, ImageState::Ready(_)));
    }
    s.next_round();
    assert!(matches!(s.get(&shown), ImageState::Ready(_)));
    assert!(s.peek(&moving).is_some());
    s.forget_unasked();
    assert!(s.peek(&left).is_none());
    assert!(s.peek(&shown).is_some());
    assert!(s.peek(&moving).is_some());
    assert!(s.peek(&person).is_some());
    assert!(matches!(settled(&s, &left).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 5);
}

/// A full-size picture (several MB decoded) is cached after one fetch, and
/// one larger than the whole budget fails once instead of reloading on
/// every redraw.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_pictures_are_cached_or_fail_once() {
    let fake = Fake::new(png(1600, 1000));
    let s = store(&fake, ImageStoreConfig::default());
    let k = ImageKey {
        fit: Fit {
            width: 2000,
            height: 2000,
        },
        ..key(1, "big")
    };
    for _ in 0..3 {
        assert_eq!(settled(&s, &k).await, ImageState::Ready((1600, 1000)));
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);

    let tiny = store(
        &fake,
        ImageStoreConfig {
            cache_bytes: 1000,
            ..ImageStoreConfig::default()
        },
    );
    for _ in 0..3 {
        assert_eq!(
            settled(&tiny, &k).await,
            ImageState::Failed(ImageFailure::Decode(DecodeFailure::TooLarge))
        );
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_over_the_byte_limit_says_it_is_too_large() {
    let fake = Fake::new(vec![0; MAX_INPUT_BYTES + 1]);
    let s = store(&fake, ImageStoreConfig::default());
    assert_eq!(
        settled(&s, &key(1, "huge")).await,
        ImageState::Failed(ImageFailure::Decode(DecodeFailure::TooLarge))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unmeasured_box_loads_nothing() {
    let fake = Fake::new(png(2, 2));
    let s = store(&fake, ImageStoreConfig::default());
    let k = ImageKey {
        fit: Fit {
            width: 0,
            height: 10,
        },
        ..key(1, "a")
    };
    assert!(matches!(s.get(&k), ImageState::Failed(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_panicking_prepare_fails_the_picture_instead_of_hanging() {
    let fake = Fake::new(png(2, 2));
    let fetch: Arc<dyn MediaFetch> = Arc::clone(&fake) as Arc<dyn MediaFetch>;
    let s: ImageStore<()> = ImageStore::new(
        fetch,
        // A panic without its message and backtrace (G-741).
        |_d| std::panic::resume_unwind(Box::new("prepare failed")),
        ImageStoreConfig::default(),
        tokio::runtime::Handle::current(),
    );
    let k = key(1, "a");
    s.get(&k);
    assert!(matches!(settled(&s, &k).await, ImageState::Failed(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconnect_retries_fetch_failures_but_not_bad_pictures() {
    let fake = Fake::new(png(2, 2));
    *fake.fail.lock().unwrap() = true;
    let s = store(&fake, ImageStoreConfig::default());
    let gone = key(1, "a");
    s.get(&gone);
    assert_eq!(
        settled(&s, &gone).await,
        ImageState::Failed(ImageFailure::Unavailable)
    );
    *fake.fail.lock().unwrap() = false;
    *fake.body.lock().unwrap() = b"junk".to_vec();
    let bad = key(1, "b");
    s.get(&bad);
    assert!(matches!(
        settled(&s, &bad).await,
        ImageState::Failed(ImageFailure::Decode(_))
    ));
    *fake.body.lock().unwrap() = png(2, 2);
    s.retry_unavailable(session(1));
    assert_eq!(settled(&s, &gone).await, ImageState::Ready((2, 2)));
    assert!(matches!(
        s.get(&bad),
        ImageState::Failed(ImageFailure::Decode(_))
    ));
}

/// Edge case: decoders slower than the network. A fetched body keeps its
/// global slot until it is decoded, so bodies waiting for a decoder never
/// pile up past the global limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetched_bodies_waiting_for_a_decoder_stay_within_the_global_limit() {
    let fake = Fake::new(png(8, 8));
    let s = store(
        &fake,
        ImageStoreConfig {
            global: 2,
            decoders: 1,
            ..ImageStoreConfig::default()
        },
    );
    let busy = Arc::clone(&s.inner.decoders).acquire_owned().await.unwrap();
    let keys: Vec<_> = (0..5).map(|n| key(1, &format!("a{n}"))).collect();
    for k in &keys {
        assert!(matches!(s.get(k), ImageState::Loading));
    }
    until_and_stays("two bodies held", Duration::from_millis(50), || {
        fake.fetches.load(Ordering::SeqCst) == 2
    })
    .await;
    drop(busy);
    for k in &keys {
        assert!(matches!(settled(&s, k).await, ImageState::Ready(_)));
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 5);
}

/// A large photo waits while another fills the memory for decodes, and one
/// that needs more than there is still runs, alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_picture_waits_for_the_memory_its_decode_takes() {
    let fake = Fake::new(png(2000, 1500));
    let config = ImageStoreConfig {
        decode_bytes: 8 * share::UNIT,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let memory = Arc::clone(&s.inner.decode_memory);
    let other = memory.acquire_owned().await.unwrap();
    let k = key(1, "large");
    s.get(&k);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.get(&k), ImageState::Loading);
    assert_eq!(s.inner.decoders.available_permits(), config.decoders);
    drop(other);
    assert!(matches!(settled(&s, &k).await, ImageState::Ready(_)));
    assert_eq!(s.inner.decode_memory.available_permits(), 8);
}

/// The disk write runs after the picture is shown: waits for it.
async fn on_disk(disk: &Disk, k: &ImageKey) {
    let key = k.source.blob_key().unwrap();
    until("the copy on disk", || disk.cache.get(&key).is_some()).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pictures_are_kept_on_disk_and_read_back_without_a_fetch() {
    let disk = Disk::new("read-back");
    let fake = Fake::new(png(8, 8));
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let k = key(1, "a1");
    let first = store(&fake, ImageStoreConfig::default());
    assert!(matches!(settled(&first, &k).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
    on_disk(&disk, &k).await;

    // A new store (a restart) finds the bytes on disk.
    let second = store(&fake, ImageStoreConfig::default());
    assert!(matches!(settled(&second, &k).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bad_bytes_never_reach_the_disk_and_a_damaged_copy_is_fetched_again() {
    let disk = Disk::new("damaged");
    let fake = Fake::new(b"not a picture".to_vec());
    *fake.disk.lock().unwrap() = Some(Arc::clone(&disk.cache));
    let k = key(1, "a1");
    let s = store(&fake, ImageStoreConfig::default());
    assert!(matches!(settled(&s, &k).await, ImageState::Failed(_)));
    assert!(disk.cache.get(&k.source.blob_key().unwrap()).is_none());

    // A damaged disk copy: dropped, and the retry fetches a good one.
    disk.cache
        .put(&k.source.blob_key().unwrap(), b"\x89PNG broken")
        .unwrap();
    *fake.body.lock().unwrap() = png(8, 8);
    let fresh = store(&fake, ImageStoreConfig::default());
    assert!(matches!(
        settled(&fresh, &k).await,
        ImageState::Failed(ImageFailure::Unavailable)
    ));
    until("the damaged copy to go", || disk.cache.used() == 0).await;
    let before = fake.fetches.load(Ordering::SeqCst);
    fresh.retry(&k);
    assert!(matches!(settled(&fresh, &k).await, ImageState::Ready(_)));
    assert_eq!(fake.fetches.load(Ordering::SeqCst), before + 1);
    on_disk(&disk, &k).await;
}

/// A GIF of a 4 x 2 and then, in the same canvas, another picture.
fn gif() -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = image::codecs::gif::GifEncoder::new(&mut out);
    for c in [0, 255] {
        let img = image::RgbaImage::from_pixel(4, 2, image::Rgba([c, c, c, 255]));
        let delay = image::Delay::from_numer_denom_ms(40, 1);
        e.encode_frame(image::Frame::from_parts(img, 0, 0, delay))
            .unwrap();
    }
    drop(e);
    out
}

async fn next(a: &mut super::Animation<(u32, u32)>) -> Option<((u32, u32), Duration)> {
    tokio::time::timeout(Duration::from_secs(5), a.next())
        .await
        .expect("a frame or the end")
}

#[tokio::test]
async fn an_animation_plays_round_until_it_is_dropped() {
    let fake = Fake::new(gif());
    let config = ImageStoreConfig {
        animations: 1,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let mut a = s.play(&key(1, "a"));
    for _ in 0..5 {
        let frame = next(&mut a).await;
        assert_eq!(frame, Some(((4, 2), Duration::from_millis(40))));
    }
    assert_eq!(fake.fetches.load(Ordering::SeqCst), 1, "fetched once");
    // The only slot is taken until the first one goes.
    let mut b = s.play(&key(1, "b"));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), b.next())
            .await
            .is_err()
    );
    drop(a);
    assert!(next(&mut b).await.is_some());
}

/// Emoji and profile pictures play for as long as they are on screen; a GIF
/// starts beside them.
#[tokio::test]
async fn emoji_and_gifs_have_slots_of_their_own() {
    let fake = Fake::new(gif());
    let config = ImageStoreConfig {
        animations: 1,
        small_animations: 2,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let of = |source| ImageKey {
        source,
        ..key(1, "x")
    };
    let mut emoji = s.play(&of(ImageSource::Emoji(3)));
    let face = ImageSource::avatar("face", AvatarSize::Original).unwrap();
    let mut face = s.play(&of(face));
    let mut picture = s.play(&key(1, "gif"));
    for a in [&mut emoji, &mut face, &mut picture] {
        assert!(next(a).await.is_some());
    }
    let mut third = s.play(&of(ImageSource::Emoji(4)));
    let waits = tokio::time::timeout(Duration::from_millis(100), third.next());
    assert!(waits.await.is_err());
}

#[tokio::test]
async fn animations_share_a_budget_of_frame_pixels() {
    let fake = Fake::new(gif());
    let config = ImageStoreConfig {
        animation_pixels: 4 * 2,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, config);
    let mut a = s.play(&key(1, "a"));
    assert!(next(&mut a).await.is_some());
    let mut b = s.play(&key(1, "b"));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), b.next())
            .await
            .is_err()
    );
    drop(a);
    assert!(next(&mut b).await.is_some());

    // One larger than the whole budget still plays, alone.
    let small = ImageStoreConfig {
        animation_pixels: 1,
        ..ImageStoreConfig::default()
    };
    let s = store(&fake, small);
    assert!(next(&mut s.play(&key(1, "c"))).await.is_some());
}

/// Edge case: the session ends while an animation plays; what was decoded
/// ahead may still come, then it is over, and nothing plays for it again.
#[tokio::test]
async fn an_animation_ends_with_its_session_or_when_it_cannot_be_read() {
    let fake = Fake::new(gif());
    let s = store(&fake, ImageStoreConfig::default());
    let mut a = s.play(&key(1, "a"));
    assert!(next(&mut a).await.is_some());
    s.end_session(session(1));
    let mut left = 0;
    while next(&mut a).await.is_some() {
        left += 1;
    }
    assert!(left <= 4, "{left}");
    assert_eq!(next(&mut s.play(&key(1, "a"))).await, None);

    // A still has nothing to play, and neither has a file that is gone.
    *fake.body.lock().unwrap() = png(4, 2);
    assert_eq!(next(&mut s.play(&key(2, "a"))).await, None);
    *fake.fail.lock().unwrap() = true;
    assert_eq!(next(&mut s.play(&key(2, "b"))).await, None);
}

/// Dropping a runtime waits for its blocking tasks, so an animation that
/// waits for its reader may not be one (G-574).
#[test]
fn an_animation_does_not_hold_up_the_end_of_the_runtime() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let fake = Fake::new(gif());
    let s = {
        let _in = rt.enter();
        store(&fake, ImageStoreConfig::default())
    };
    let (done, ended) = std::sync::mpsc::channel();
    let (first, started) = std::sync::mpsc::channel();
    rt.spawn(async move {
        let mut a = s.play(&key(1, "a"));
        let frame = next(&mut a).await;
        first.send((a, frame)).unwrap();
    });
    let (a, frame) = started.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(frame.is_some());
    std::thread::spawn(move || {
        drop(rt);
        done.send(()).unwrap();
    });
    ended
        .recv_timeout(Duration::from_secs(10))
        .expect("the runtime ends while the animation is held");
    drop(a);
}
