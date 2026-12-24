//! The shares of the memory for decodes and of the animations that play at
//! once, by the size a picture has.

use std::sync::Arc;

use tokio::sync::OwnedSemaphorePermit;

use super::super::decode::{Fit, decode_weight, frame_pixels};
use super::Inner;

/// What one permit of the memory for decodes stands for, bytes.
pub(super) const UNIT: u64 = 1024 * 1024;

/// `bytes` in whole units, at least one.
pub(super) fn units(bytes: u64) -> u32 {
    u32::try_from(bytes.div_ceil(UNIT).max(1)).unwrap_or(u32::MAX)
}

impl<P: Clone + Send + Sync + 'static> Inner<P> {
    /// The memory that decoding `bytes` for `fit` takes, once it is free:
    /// large photos are decoded one after the other, small ones side by side.
    pub(super) async fn decode_share(
        &self,
        bytes: Arc<Vec<u8>>,
        fit: Fit,
    ) -> Option<OwnedSemaphorePermit> {
        let weight = tokio::task::spawn_blocking(move || decode_weight(&bytes, fit)).await;
        let share = units(weight.ok()?).min(units(self.config.decode_bytes));
        Arc::clone(&self.decode_memory)
            .acquire_many_owned(share)
            .await
            .ok()
    }

    /// The share of the animation budget `bytes` plays under, sized by the
    /// frames its header declares.
    pub(super) async fn animation_share(
        &self,
        bytes: Arc<Vec<u8>>,
    ) -> Option<OwnedSemaphorePermit> {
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
}
