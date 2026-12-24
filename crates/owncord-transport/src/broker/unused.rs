//! Lets go of files from other sites that nobody asks for any more. The
//! decoded picture lives elsewhere: only an animation that starts again,
//! another size or saving it reads the file once more.

use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use super::cache::{ByteCache, CacheKey, Cached, entry_weight};
use super::handles::State;
use super::{Broker, lock};

/// A file nobody asked for in this long goes. It is looked at this often, so
/// it stays up to twice as long.
const KEPT_UNUSED: Duration = Duration::from_secs(120);

impl Broker {
    /// Lets go of the files used longest ago until the cache holds at most
    /// `max_bytes`: for when the window is hidden or a channel was left. The
    /// text of previews stays, it is small. A file that is asked for again is
    /// fetched again.
    pub fn trim(&self, max_bytes: usize) {
        lock(&self.state).cache.trim_images(max_bytes);
    }

    /// Caches an image that was fetched for `partition` unless that ended
    /// meanwhile.
    pub(super) fn keep_image(
        &self,
        partition: &str,
        generation: u64,
        key: &str,
        bytes: &Arc<Vec<u8>>,
    ) {
        let Some(mut state) = self.current(partition, generation) else {
            return;
        };
        let image = Cached::Image(Arc::clone(bytes));
        state.cache.put(partition, key, image);
        if !state.sweeping {
            state.sweeping = true;
            let since = state.cache.tick;
            // detached: ends once no image is left or the broker is gone; a panic
            // leaves the images under the byte cap alone.
            tokio::spawn(sweep(Arc::downgrade(&self.state), since));
        }
    }
}

/// Drops unused images until none is left, so an app at rest wakes for
/// nothing. `since` is the last use before the first wait.
async fn sweep(state: Weak<Mutex<State>>, mut since: u64) {
    loop {
        tokio::time::sleep(KEPT_UNUSED).await;
        let Some(state) = state.upgrade() else {
            return;
        };
        let mut state: MutexGuard<'_, State> = lock(&state);
        if !state.cache.drop_images_unused_since(since) {
            state.sweeping = false;
            return;
        }
        since = state.cache.tick;
    }
}

impl ByteCache {
    fn is_image(&self, key: &CacheKey) -> bool {
        matches!(self.entries.get(key), Some((Cached::Image(_), _)))
    }

    /// Drops the entry last used at `tick`.
    fn drop_used_at(&mut self, tick: u64) {
        if let Some(key) = self.order.remove(&tick)
            && let Some((gone, _)) = self.entries.remove(&key)
        {
            self.used = self.used.saturating_sub(entry_weight(&key, &gone));
        }
    }

    /// Drops the images nobody asked for after `tick`. Returns whether any
    /// image is left.
    fn drop_images_unused_since(&mut self, tick: u64) -> bool {
        let images = self.order.iter().filter(|(_, key)| self.is_image(key));
        let images: Vec<u64> = images.map(|(used, _)| *used).collect();
        let left = images.last().is_some_and(|newest| *newest > tick);
        for used in images.into_iter().take_while(|used| *used <= tick) {
            self.drop_used_at(used);
        }
        left
    }

    /// Drops images, the one used longest ago first, until at most
    /// `max_bytes` are held.
    fn trim_images(&mut self, max_bytes: usize) {
        let images = self.order.iter().filter(|(_, key)| self.is_image(key));
        let images: Vec<u64> = images.map(|(used, _)| *used).collect();
        for used in images {
            if self.used <= max_bytes {
                return;
            }
            self.drop_used_at(used);
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::super::ImageRef;
    use super::super::cache::PreviewData;
    use super::*;

    const SITE: &str = "p";

    fn url(name: &str) -> String {
        format!("https://img.example/{name}.gif")
    }

    fn keep(broker: &Broker, name: &str, bytes: usize) {
        let (state, generation) = broker.opened(SITE).unwrap();
        drop(state);
        let key = format!("image:{}", url(name));
        broker.keep_image(SITE, generation, &key, &Arc::new(vec![7; bytes]));
    }

    fn held(broker: &Broker) -> usize {
        lock(&broker.state).cache.entries.len()
    }

    fn sweeping(broker: &Broker) -> bool {
        lock(&broker.state).sweeping
    }

    fn broker() -> Broker {
        let broker = Broker::new();
        broker.open_partition(SITE);
        broker
    }

    async fn rest() {
        tokio::time::sleep(KEPT_UNUSED + Duration::from_secs(1)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_file_nobody_asks_for_goes_after_a_while() {
        let broker = broker();
        keep(&broker, "a", 1_000);
        keep(&broker, "b", 1_000);
        tokio::time::sleep(KEPT_UNUSED / 2).await;
        let again = url("a");
        broker.image(SITE, ImageRef::Url(&again)).await.unwrap();
        rest().await;
        // "a" was asked for since the wait began, "b" came after it began.
        assert_eq!(held(&broker), 2);
        rest().await;
        assert_eq!(held(&broker), 0);
        assert_eq!(lock(&broker.state).cache.used, 0);
        assert!(!sweeping(&broker), "nothing is left to wake for");
        keep(&broker, "c", 1_000);
        rest().await;
        assert_eq!(held(&broker), 0, "the next file goes too");
    }

    /// Edge case: a server's view ends and opens again while its files wait
    /// to go.
    #[tokio::test(start_paused = true)]
    async fn a_partition_that_ends_leaves_no_wait_behind() {
        let broker = broker();
        keep(&broker, "a", 1_000);
        broker.end_partition(SITE);
        rest().await;
        assert!(!sweeping(&broker));
        broker.open_partition(SITE);
        keep(&broker, "b", 1_000);
        rest().await;
        assert_eq!(held(&broker), 0);
    }

    /// The oldest go first, and the text of a preview stays.
    #[tokio::test(start_paused = true)]
    async fn a_trim_keeps_the_newest_files_and_the_previews() {
        let broker = broker();
        let text = Cached::Preview(PreviewData::default());
        lock(&broker.state).cache.put(SITE, "preview:x", text);
        for name in ["a", "b", "c"] {
            keep(&broker, name, 1_000);
        }
        broker.trim(2_500);
        let has = |name: &str| {
            let key = (SITE.to_owned(), format!("image:{}", url(name)));
            lock(&broker.state).cache.entries.contains_key(&key)
        };
        assert_eq!([has("a"), has("b"), has("c")], [false, true, true]);
        broker.trim(0);
        assert_eq!(held(&broker), 1, "only the preview");
        let state = lock(&broker.state);
        assert_eq!(state.cache.order.len(), 1, "the index follows");
    }
}
