//! Pictures in messages (UI-18, D-154): the app's one `ImageStore`, holding
//! GPUI images, and a tick entity that views observe to redraw when a
//! picture finishes loading.

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{App, AppContext as _, Entity, Global, RenderImage};
use owncord_bridge::Tokio;
use owncord_client::images::{
    DecodedImage, Fit, ImageKey, ImageSource, ImageState, ImageStore, ImageStoreConfig, MediaFetch,
};
use owncord_client::types::{ImageHash, SessionId};
use owncord_viewmodel::{ConnectionBadge, ViewModels};

/// Bumped whenever a picture finished loading or failed.
pub struct PictureTick;

/// The app's pictures.
#[derive(Clone)]
pub struct Pictures {
    store: ImageStore<Arc<RenderImage>>,
    tick: Entity<PictureTick>,
}

impl Global for Pictures {}

fn prepare(d: DecodedImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![d.into_frame()]))
}

/// Starts the picture store; without a tokio runtime nothing loads.
pub fn init_pictures(fetch: Arc<dyn MediaFetch>, cx: &mut App) {
    let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
        return;
    };
    let store = ImageStore::new(fetch, prepare, ImageStoreConfig::default(), handle);
    let tick = cx.new(|_| PictureTick);
    let mut ready = store.subscribe();
    let weak = tick.downgrade();
    cx.spawn(async move |cx| {
        while ready.changed().await.is_ok() {
            if weak.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
    cx.set_global(Pictures { store, tick });
}

impl Pictures {
    /// The tick to observe, if the store runs.
    pub fn tick(cx: &App) -> Option<Entity<PictureTick>> {
        cx.try_global::<Self>().map(|p| p.tick.clone())
    }

    /// Attachment `id` of `session` decoded for a box of `width` x `height`
    /// physical pixels; starts loading it if needed.
    pub fn attachment(
        session: SessionId,
        id: &str,
        width: u32,
        height: u32,
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        Self::get(key(session, id, width, height), cx)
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

    fn get(key: Option<ImageKey>, cx: &App) -> ImageState<Arc<RenderImage>> {
        match (cx.try_global::<Self>(), key) {
            (Some(p), Some(k)) => p.store.get(&k),
            _ => ImageState::Failed(owncord_client::images::ImageFailure::Unavailable),
        }
    }

    /// Tries a failed attachment again.
    pub fn retry(session: SessionId, id: &str, width: u32, height: u32, cx: &App) {
        if let (Some(p), Some(k)) = (cx.try_global::<Self>(), key(session, id, width, height)) {
            p.store.retry(&k);
        }
    }

    /// What to call when a session ends: drops its pictures and stops its
    /// loads.
    pub fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
        let store = cx.try_global::<Self>().map(|p| p.store.clone());
        move |session| {
            if let Some(store) = &store {
                store.end_session(session);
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

fn external_key(session: SessionId, url: &str, width: u32, height: u32) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::external(url)?,
        fit: Fit { width, height },
    })
}

fn key(session: SessionId, id: &str, width: u32, height: u32) -> Option<ImageKey> {
    Some(ImageKey {
        session,
        source: ImageSource::attachment(id, false)?,
        fit: Fit { width, height },
    })
}
