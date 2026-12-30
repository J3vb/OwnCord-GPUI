// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! Opaque image handles and what an open partition holds, under one lock.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use tokio::sync::Semaphore;

use super::cache::ByteCache;

/// An opaque name for a preview image. It names a vetted URL without handing
/// the URL to the caller, and only the partition it was minted for accepts
/// it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageHandle(pub(super) String);

/// What [`Broker::image`](crate::Broker::image) fetches.
#[derive(Clone, Copy, Debug)]
pub enum ImageRef<'a> {
    /// A handle from an [`ExternalPreview`](crate::ExternalPreview) of the same partition.
    Handle(&'a ImageHandle),
    /// A URL the caller already holds (an image link in a message, a GIF).
    Url(&'a str),
}

/// Handles kept per partition before the oldest is forgotten; a forgotten
/// handle's image is refused as expired, and the caller asks once more for
/// the preview.
pub(super) const MAX_HANDLES: usize = 4096;
/// A longer URL is refused before any work, and a longer preview image URL
/// is dropped. This bounds what `Handles` and the cache keys hold.
pub(super) const MAX_URL_BYTES: usize = 2048;

/// One partition's handles, oldest first. One URL has one handle, so
/// asking for the same preview again does not use up the cap.
pub(super) struct Handles {
    pub(super) by_id: HashMap<String, String>,
    pub(super) by_url: HashMap<String, String>,
    pub(super) order: VecDeque<String>,
}

impl Handles {
    pub(super) fn new() -> Self {
        Self {
            by_id: HashMap::new(),
            by_url: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub(super) fn insert(&mut self, id: String, url: String) {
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
/// [`Broker::end_partition`](crate::Broker::end_partition) from one that started after it, so a late
/// result never lands in a partition that was ended (and maybe opened
/// again). `gate` is its share of the process-wide permits.
pub(super) struct Live {
    pub(super) generation: u64,
    pub(super) handles: Handles,
    pub(super) gate: Arc<Semaphore>,
}

/// Everything partitioned, under one lock.
pub(super) struct State {
    pub(super) next_generation: u64,
    /// Handle ids are unique across partitions and generations, so a handle
    /// from one partition can never name another's image.
    pub(super) next_handle: u64,
    pub(super) live: HashMap<String, Live>,
    pub(super) cache: ByteCache,
    /// The task that drops unused images runs.
    pub(super) sweeping: bool,
}

impl State {
    pub(super) fn is_current(&self, partition: &str, generation: u64) -> bool {
        self.live
            .get(partition)
            .is_some_and(|l| l.generation == generation)
    }

    /// The handle for `url` in this partition: the one it already has, or a
    /// new one. `None` once the partition ended or was opened again.
    pub(super) fn mint(
        &mut self,
        partition: &str,
        generation: u64,
        url: String,
    ) -> Option<ImageHandle> {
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
