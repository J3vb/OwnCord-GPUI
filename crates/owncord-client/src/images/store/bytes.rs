//! A picture's file: from the disk cache, which takes none of its server's
//! slots, else from the server or through the broker.

use std::sync::Arc;

use owncord_persist::BlobCache;
use owncord_transport::TransportError;

use super::super::decode::{DecodeFailure, MAX_INPUT_BYTES};
use super::queue::{LetGo, Slot, Slots, Wanted};
use super::{AvatarSize, ImageFailure, ImageKey, ImageSource, Inner, external_failure, moving_key};

/// Why a load brought no picture.
pub(super) enum Stopped {
    /// It left the queue.
    LetGo(LetGo),
    Failed(ImageFailure),
}

impl From<LetGo> for Stopped {
    fn from(l: LetGo) -> Self {
        Self::LetGo(l)
    }
}

impl From<ImageFailure> for Stopped {
    fn from(f: ImageFailure) -> Self {
        Self::Failed(f)
    }
}

/// The bytes of a picture and where they came from.
pub(super) struct Loaded {
    pub(super) bytes: Arc<Vec<u8>>,
    /// The global slot the bytes are held under.
    pub(super) all: Slot,
    /// Where the disk cache keeps them.
    pub(super) blobs: Option<Place>,
    pub(super) from_disk: bool,
    /// The server says the original of this still moves.
    pub(super) moves: bool,
}

/// A disk cache and the name of a picture's bytes in it.
type Place = (Arc<BlobCache>, String);

impl<P: Clone + Send + Sync + 'static> Inner<P> {
    /// The bytes of `key`: from the disk cache, else fetched.
    pub(super) async fn bytes(
        &self,
        key: &ImageKey,
        permits: &Slots,
        wanted: &Arc<Wanted>,
    ) -> Result<Loaded, Stopped> {
        // Bytes in hand keep their global slot until they are decoded and,
        // when fetched, written to disk, so the bodies held at once stay
        // within the global limit however slow the decoders or the disk are;
        // the session's own slot frees once the bytes are in. The session
        // slot comes first, so a load waiting on it holds no global slot.
        // Images from other sites count against slots of their own, so a
        // stalling site never keeps the server's pictures waiting.
        let global = if key.source.is_external() {
            &self.external_global
        } else {
            &self.global
        };
        if let Some(place) = self.place(key) {
            let all = global.take(wanted).await?;
            if let Some((bytes, moves)) = on_disk(key, &place).await {
                return Ok(kept(bytes, moves, &place, all));
            }
        }
        let mine = permits.take(wanted).await?;
        let all = global.take(wanted).await?;
        // Another size of it may have been fetched while this one waited, or
        // the disk cache of a new session has opened.
        let place = self.place(key);
        if let Some(place) = &place
            && let Some((bytes, moves)) = on_disk(key, place).await
        {
            return Ok(kept(bytes, moves, place, all));
        }
        let (bytes, moves) = self.fetched(key).await?;
        drop(mine);
        let blobs = place.map(|(b, k)| (b, if moves { moving_key(&k) } else { k }));
        Ok(Loaded {
            bytes,
            all,
            blobs,
            from_disk: false,
            moves,
        })
    }

    /// Where the disk cache keeps `key`; `None` for what is not kept, or
    /// while the session's cache is not open.
    fn place(&self, key: &ImageKey) -> Option<Place> {
        let name = key.source.blob_key()?;
        Some((self.fetch.blobs(key.session)?, name))
    }

    /// The bytes of `key` from its server or site, and whether the original
    /// of the still they are moves.
    async fn fetched(&self, key: &ImageKey) -> Result<(Arc<Vec<u8>>, bool), ImageFailure> {
        let source = match &key.source {
            ImageSource::External(url) => {
                let bytes = self.fetch.external(key.session, Arc::clone(url)).await;
                return Ok((bytes.map_err(external_failure)?, false));
            }
            ImageSource::PreviewImage(url) => {
                let bytes = self.fetch.preview_image(key.session, Arc::clone(url)).await;
                return Ok((bytes.map_err(external_failure)?, false));
            }
            source => source,
        };
        let cap = u64::try_from(MAX_INPUT_BYTES).unwrap_or(u64::MAX);
        let path = source.path().ok_or(ImageFailure::Unavailable)?;
        let mut reply = self.fetch.fetch(key.session, path, cap).await;
        // No small still of it: the file itself.
        if let (true, ImageSource::Avatar { id, .. }, Err(TransportError::Http { .. })) =
            (is_still(source), source, &reply)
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
        Ok((Arc::new(reply.bytes), reply.animated))
    }
}

/// Whether `source` is a small still the server makes of a file.
fn is_still(source: &ImageSource) -> bool {
    matches!(source, ImageSource::Avatar { size, .. } if *size != AvatarSize::Original)
}

/// The bytes the disk cache has for `key`, and whether its original moves.
async fn on_disk(key: &ImageKey, (blobs, name): &Place) -> Option<(Vec<u8>, bool)> {
    let (blobs, name, still) = (Arc::clone(blobs), name.clone(), is_still(&key.source));
    tokio::task::spawn_blocking(move || {
        blobs.get(&name).map(|bytes| (bytes, false)).or_else(|| {
            let bytes = still.then(|| blobs.get(&moving_key(&name))).flatten()?;
            Some((bytes, true))
        })
    })
    .await
    .ok()
    .flatten()
}

fn kept(bytes: Vec<u8>, moves: bool, (blobs, name): &Place, all: Slot) -> Loaded {
    let name = if moves {
        moving_key(name)
    } else {
        name.clone()
    };
    Loaded {
        bytes: Arc::new(bytes),
        all,
        blobs: Some((Arc::clone(blobs), name)),
        from_disk: true,
        moves,
    }
}
