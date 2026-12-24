// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! The byte budget of the fetches in flight and the byte-weighted result
//! cache.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::MAX_CACHE_ENTRIES;

// --- Budgets and cache -----------------------------------------------------------

/// A process-wide byte budget shared by every in-flight fetch: a reader
/// reserves each chunk before keeping it, and a read that would take the
/// total past the limit is refused rather than queued.
pub(super) struct ByteBudget {
    pub(super) limit: usize,
    pub(super) used: AtomicUsize,
}

impl ByteBudget {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            used: AtomicUsize::new(0),
        }
    }

    pub(super) fn try_reserve(&self, n: usize) -> bool {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(n).filter(|total| *total <= self.limit)
            })
            .is_ok()
    }

    pub(super) fn release(&self, n: usize) {
        self.used.fetch_sub(n, Ordering::AcqRel);
    }
}

/// What one fetch holds against the budget; returned to it on drop.
pub(super) struct Reservation<'a> {
    pub(super) budget: &'a ByteBudget,
    pub(super) held: usize,
}

impl Reservation<'_> {
    pub(super) fn grow(&mut self, n: usize) -> bool {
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
pub(super) struct PreviewData {
    pub(super) title: Option<String>,
    pub(super) description: Option<String>,
    pub(super) site_name: Option<String>,
    pub(super) image_url: Option<String>,
    pub(super) image_width: Option<u32>,
    pub(super) image_height: Option<u32>,
}

impl PreviewData {
    pub(super) fn weight(&self) -> usize {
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
pub(super) enum Cached {
    Preview(PreviewData),
    Image(Arc<Vec<u8>>),
}

impl Cached {
    pub(super) fn weight(&self) -> usize {
        match self {
            Cached::Preview(p) => p.weight(),
            Cached::Image(bytes) => bytes.len(),
        }
    }
}

pub(super) type CacheKey = (String, String);

/// What one entry costs the budget: its value, plus its key, which is held
/// twice (in `entries` and in `order`).
pub(super) fn entry_weight(key: &CacheKey, value: &Cached) -> usize {
    value.weight() + 2 * (key.0.len() + key.1.len())
}

/// Byte-weighted LRU keyed by (partition, kind + URL), one budget and one
/// entry cap for all partitions. The partition is part of the key, not a
/// filter on the way out, so one server's previews can never answer for
/// another's. `order` indexes the entries by last use, so an eviction takes
/// the oldest without scanning.
pub(super) struct ByteCache {
    pub(super) budget: usize,
    pub(super) max_entries: usize,
    pub(super) used: usize,
    pub(super) tick: u64,
    pub(super) entries: HashMap<CacheKey, (Cached, u64)>,
    pub(super) order: BTreeMap<u64, CacheKey>,
}

impl ByteCache {
    pub(super) fn new(budget: usize) -> Self {
        Self {
            budget,
            max_entries: MAX_CACHE_ENTRIES,
            used: 0,
            tick: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    pub(super) fn get(&mut self, partition: &str, key: &str) -> Option<Cached> {
        let k = (partition.to_owned(), key.to_owned());
        let entry = self.entries.get_mut(&k)?;
        self.tick += 1;
        self.order.remove(&entry.1);
        entry.1 = self.tick;
        self.order.insert(self.tick, k);
        Some(entry.0.clone())
    }

    pub(super) fn put(&mut self, partition: &str, key: &str, value: Cached) {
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
    pub(super) fn drop_partition(&mut self, partition: &str) {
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
