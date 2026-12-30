//! Pictures in messages (UI-18, D-154): the app's one `ImageStore`, holding
//! GPUI images, the previews of pages on other sites (D-211), and a tick
//! entity that views observe to redraw when a picture or a preview arrives.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{App, AppContext as _, AsyncApp, Entity, Global, RenderImage, Task};
use owncord_bridge::Tokio;
use owncord_client::images::{
    Animation, DecodedImage, Fit, ImageKey, ImageSource, ImageState, ImageStore, ImageStoreConfig,
    MediaFetch, PreviewState, SitePreviews,
};
use owncord_client::types::{ImageHash, SessionId};
use owncord_viewmodel::{ConnectionBadge, ViewModels};

/// Bumped whenever a picture, a preview or a text file arrived or failed.
pub struct PictureTick;

/// The app's pictures.
#[derive(Clone)]
pub struct Pictures {
    fetch: Arc<dyn MediaFetch>,
    store: ImageStore<Picture>,
    previews: SitePreviews,
    tick: Entity<PictureTick>,
    /// Counts how often the consent for other sites was taken back.
    round: Arc<AtomicU64>,
}

impl Global for Pictures {}

/// A picture as the store keeps it.
#[derive(Clone)]
pub struct Picture {
    /// The picture; an animation's first frame, or one of its frames.
    pub image: Arc<RenderImage>,
    animated: bool,
}

fn prepare(d: DecodedImage) -> Picture {
    Picture {
        animated: d.animated,
        image: Arc::new(RenderImage::new(vec![d.into_frame()])),
    }
}

/// Starts the picture store; without a tokio runtime nothing loads.
pub fn init_pictures(fetch: Arc<dyn MediaFetch>, cx: &mut App) {
    let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
        return;
    };
    let previews = SitePreviews::new(Arc::clone(&fetch), handle.clone());
    let store = ImageStore::new(
        Arc::clone(&fetch),
        prepare,
        ImageStoreConfig::default(),
        handle,
    );
    let tick = cx.new(|_| PictureTick);
    for mut ready in [store.subscribe(), previews.subscribe()] {
        let weak = tick.downgrade();
        cx.spawn(async move |cx| {
            while ready.changed().await.is_ok() {
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    cx.observe(&tick, |_, cx| crate::avatars::redraw_waiting(cx))
        .detach();
    cx.set_global(Pictures {
        fetch,
        store,
        previews,
        tick,
        round: Arc::default(),
    });
}

/// Keeps half as many decoded pictures while the main window cannot be
/// seen (section 4.8), and as many as before once it can.
pub fn set_pictures_in_view(visible: bool, cx: &mut App) {
    if let Some(p) = cx.try_global::<Pictures>() {
        let full = ImageStoreConfig::default().cache_bytes;
        p.store
            .set_cache_bytes(if visible { full } else { full / 2 });
    }
    if visible {
        cx.set_global(WindowGone::default());
    }
}

/// How long the app goes on without its main window before the pictures in
/// messages leave the memory.
const KEPT_WITHOUT_WINDOW: Duration = Duration::from_secs(30);

/// Waits for [`KEPT_WITHOUT_WINDOW`] to pass.
#[derive(Default)]
struct WindowGone {
    _wait: Option<Task<()>>,
}

impl Global for WindowGone {}

/// The main window closed to the tray. Unless it is back soon, the pictures
/// that no other window shows leave the memory; the disk cache brings them
/// back.
pub fn main_window_gone(cx: &mut App) {
    set_pictures_in_view(false, cx);
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(KEPT_WITHOUT_WINDOW).await;
        forget_unshown(cx).await;
        cx.update(|cx| {
            if let Some(p) = cx.try_global::<Pictures>() {
                p.fetch.trim_site_files(0);
            }
        });
    });
    cx.set_global(WindowGone { _wait: Some(task) });
}

/// How long after leaving a channel its pictures stay in memory: going
/// back within it shows them at once.
const KEPT_AFTER_LEAVING: Duration = Duration::from_secs(15);
/// Time for every window to draw once.
const ONE_DRAW: Duration = Duration::from_secs(1);

/// Lets go of a channel's pictures some seconds after the user left it
/// (section 8 "Memory"); the disk cache brings them back. A picture that any
/// window still shows stays: each window draws once, and what that asks for
/// is kept.
pub fn forget_left_pictures(models: &Entity<ViewModels>, cx: &mut App) {
    let navigator = models.read(cx).navigator.clone();
    let mut open = navigator.read(cx).main();
    // Leaving again starts the wait again.
    let mut _leaving = Task::ready(());
    cx.observe(&navigator, move |navigator, cx| {
        let now = navigator.read(cx).main();
        if now == open {
            return;
        }
        open = now;
        _leaving = cx.spawn(async move |cx| {
            cx.background_executor().timer(KEPT_AFTER_LEAVING).await;
            forget_unshown(cx).await;
        });
    })
    .detach();
}

/// Lets each window draw once, then lets go of the pictures in messages that
/// none of them asked for.
async fn forget_unshown(cx: &mut AsyncApp) {
    cx.update(|cx| {
        if let Some(p) = cx.try_global::<Pictures>() {
            p.store.next_round();
        }
        cx.refresh_windows();
    });
    cx.background_executor().timer(ONE_DRAW).await;
    cx.update(|cx| {
        if let Some(p) = cx.try_global::<Pictures>() {
            p.store.forget_unasked();
        }
    });
}

impl Pictures {
    /// The tick to observe, if the store runs.
    pub fn tick(cx: &App) -> Option<Entity<PictureTick>> {
        cx.try_global::<Self>().map(|p| p.tick.clone())
    }

    /// What the pictures are fetched with.
    pub fn fetcher(cx: &App) -> Option<Arc<dyn MediaFetch>> {
        cx.try_global::<Self>().map(|p| Arc::clone(&p.fetch))
    }

    /// Attachment `id` of `session` (the server's preview of it when
    /// `thumb`) decoded for a box of `width` x `height` physical pixels;
    /// starts loading it if needed.
    pub fn attachment(
        session: SessionId,
        id: &str,
        thumb: bool,
        (width, height): (u32, u32),
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(key(session, id, thumb, (width, height)), cx)
    }

    /// The thumbnail of a server-built link card, decoded for a box of
    /// `width` x `height` physical pixels; starts loading it if needed.
    pub fn link_card(
        session: SessionId,
        hash: &ImageHash,
        width: u32,
        height: u32,
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(Some(card_key(session, hash, width, height)), cx)
    }

    /// Tries a failed link-card thumbnail again.
    pub fn retry_link_card(
        session: SessionId,
        hash: &ImageHash,
        width: u32,
        height: u32,
        cx: &App,
    ) {
        if let Some(p) = cx.try_global::<Self>() {
            p.store.retry(&card_key(session, hash, width, height));
        }
    }

    /// The image at `url` on another site, fetched through the broker in
    /// `session`'s partition and decoded for a box of `width` x `height`
    /// physical pixels; starts loading it if needed. The caller has the
    /// user's consent (UI-21).
    pub fn external(
        session: SessionId,
        url: &str,
        width: u32,
        height: u32,
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(external_key(session, url, width, height), cx)
    }

    /// Tries a failed image from another site again.
    pub fn retry_external(session: SessionId, url: &str, width: u32, height: u32, cx: &App) {
        if let (Some(p), Some(k)) = (
            cx.try_global::<Self>(),
            external_key(session, url, width, height),
        ) {
            p.store.retry(&k);
        }
    }

    /// The preview of the page at `url` on another site, fetched through
    /// the broker in `session`'s partition; starts the fetch if needed, and
    /// stays `Loading` when no store runs. The caller has the user's consent
    /// (UI-21).
    pub fn preview(session: SessionId, url: &str, cx: &App) -> PreviewState {
        match cx.try_global::<Self>() {
            Some(p) => p.previews.get(session, url),
            None => PreviewState::Loading,
        }
    }

    /// Fetches a failed preview once more (the card's Retry).
    pub fn retry_preview(session: SessionId, url: &str, cx: &App) {
        if let Some(p) = cx.try_global::<Self>() {
            p.previews.retry(session, url);
        }
    }

    /// The picture of the preview of the page at `url`, decoded for a box
    /// of `width` x `height` physical pixels; starts loading it if needed.
    pub fn preview_image(
        session: SessionId,
        url: &str,
        width: u32,
        height: u32,
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(preview_key(session, url, width, height), cx)
    }

    /// Tries a failed preview picture again.
    pub fn retry_preview_image(session: SessionId, url: &str, width: u32, height: u32, cx: &App) {
        if let (Some(p), Some(k)) = (
            cx.try_global::<Self>(),
            preview_key(session, url, width, height),
        ) {
            p.store.retry(&k);
        }
    }

    /// The image of sticker `id`, decoded for a box of `side` x `side`
    /// physical pixels; starts loading it if needed.
    pub fn sticker(
        session: SessionId,
        id: i64,
        side: u32,
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(sticker_key(session, id, side), cx)
    }

    /// Tries a failed sticker again.
    pub fn retry_sticker(session: SessionId, id: i64, side: u32, cx: &App) {
        if let (Some(p), Some(k)) = (cx.try_global::<Self>(), sticker_key(session, id, side)) {
            p.store.retry(&k);
        }
    }

    pub(crate) fn get(key: Option<ImageKey>, cx: &App) -> ImageState<Arc<RenderImage>> {
        match (cx.try_global::<Self>(), key) {
            (Some(p), Some(k)) => match p.store.get(&k) {
                ImageState::Ready(p) => ImageState::Ready(p.image),
                ImageState::Loading => ImageState::Loading,
                ImageState::Failed(f) => ImageState::Failed(f),
            },
            _ => ImageState::Failed(owncord_client::images::ImageFailure::Unavailable),
        }
    }

    /// The picture of `source` already decoded for that box; starts nothing.
    pub fn cached(
        session: SessionId,
        source: Option<ImageSource>,
        (width, height): (u32, u32),
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        let key = ImageKey {
            session,
            source: source?,
            fit: Fit { width, height },
        };
        cx.try_global::<Self>()?.store.peek(&key).map(|p| p.image)
    }

    /// Whether `source` in `session` was asked for at that size and has not
    /// come yet ([`ImageStore::unfinished`]).
    pub fn unfinished(
        session: SessionId,
        source: Option<ImageSource>,
        (width, height): (u32, u32),
        cx: &App,
    ) -> bool {
        let fit = Fit { width, height };
        (source.zip(cx.try_global::<Self>())).is_some_and(|(source, p)| {
            p.store.unfinished(&ImageKey {
                session,
                source,
                fit,
            })
        })
    }

    /// The key of `source` in `session` decoded for a box of `width` x
    /// `height` physical pixels, when it is there and an animation.
    pub fn animation(
        session: SessionId,
        source: Option<ImageSource>,
        (width, height): (u32, u32),
        cx: &App,
    ) -> Option<ImageKey> {
        let key = ImageKey {
            session,
            source: source?,
            fit: Fit { width, height },
        };
        let p = cx.try_global::<Self>()?;
        (p.store.peek(&key)?.animated).then_some(key)
    }

    /// Whether the picture of `key` is there and moves.
    pub(crate) fn moves(key: &ImageKey, cx: &App) -> bool {
        cx.try_global::<Self>()
            .and_then(|p| p.store.peek(key))
            .is_some_and(|p| p.animated)
    }

    /// Whether the user lets `url` on another site load for `session`'s
    /// server.
    pub(crate) fn external_allowed(session: SessionId, url: &str, cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|p| p.fetch.external_allowed(session, url))
    }

    /// Plays the animation of `key`.
    pub fn play(key: &ImageKey, cx: &App) -> Option<Animation<Picture>> {
        cx.try_global::<Self>().map(|p| p.store.play(key))
    }

    /// Tries a failed attachment again.
    pub fn retry(session: SessionId, id: &str, thumb: bool, size: (u32, u32), cx: &App) {
        if let (Some(p), Some(k)) = (cx.try_global::<Self>(), key(session, id, thumb, size)) {
            p.store.retry(&k);
        }
    }

    /// How often the consent for other sites was taken back.
    pub fn consent_round(cx: &App) -> u64 {
        cx.try_global::<Self>()
            .map_or(0, |p| p.round.load(Ordering::Relaxed))
    }

    /// Drops everything fetched from other sites and stops those fetches,
    /// once the user takes the consent back. The broker goes first, so
    /// nothing the stores drop can come back from it.
    pub fn forget_external(cx: &App) {
        if let Some(p) = cx.try_global::<Self>() {
            p.fetch.forget_external();
            p.store.forget_external();
            p.round.fetch_add(1, Ordering::Relaxed);
            p.previews.forget_all();
        }
    }

    /// What to call when a session ends: drops its pictures and previews
    /// and stops their loads.
    pub fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
        let stores = cx
            .try_global::<Self>()
            .map(|p| (p.store.clone(), p.previews.clone()));
        let text_files = crate::text_files::session_ender(cx);
        move |session| {
            text_files(session);
            if let Some((store, previews)) = &stores {
                store.end_session(session);
                previews.end_session(session);
            }
        }
    }
}

/// After a reconnect, fetches again what the server did not deliver: a
/// session whose badge turns Connected again retries its unavailable
/// pictures.
pub fn follow_reconnects(models: &Entity<ViewModels>, cx: &mut App) {
    let servers = models.read(cx).servers.clone();
    let mut connected: HashSet<SessionId> = HashSet::new();
    cx.observe(&servers, move |servers, cx| {
        let Some(p) = cx.try_global::<Pictures>() else {
            return;
        };
        let now: HashSet<SessionId> = servers
            .read(cx)
            .entries()
            .iter()
            .filter(|e| e.badge == ConnectionBadge::Connected)
            .filter_map(|e| e.session)
            .collect();
        for &session in now.difference(&connected) {
            p.store.retry_unavailable(session);
            p.previews.retry_unavailable(session);
            crate::text_files::retry_unavailable(session, cx);
        }
        connected = now;
    })
    .detach();
}

fn card_key(session: SessionId, hash: &ImageHash, width: u32, height: u32) -> ImageKey {
    ImageKey {
        session,
        source: ImageSource::LinkCard(hash.clone()),
        fit: Fit { width, height },
    }
}

fn sticker_key(session: SessionId, id: i64, side: u32) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::sticker(id)?,
        fit: Fit {
            width: side,
            height: side,
        },
    })
}

fn external_key(session: SessionId, url: &str, width: u32, height: u32) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::external(url)?,
        fit: Fit { width, height },
    })
}

fn preview_key(session: SessionId, url: &str, width: u32, height: u32) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::preview_image(url)?,
        fit: Fit { width, height },
    })
}

fn key(session: SessionId, id: &str, thumb: bool, (width, height): (u32, u32)) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::attachment(id, thumb)?,
        fit: Fit { width, height },
    })
}
