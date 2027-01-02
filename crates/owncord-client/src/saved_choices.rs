//! What the user chose on one subject, kept in a file of its own: every change
//! is saved, and the ones the user made are told on. For the games, the media
//! players, the themes, the trusted sites, the volumes in a call and the
//! notification choices.
//!
//! The one lock is a leaf: nothing is locked, awaited or called back under it
//! except the sink, which only leaves the newest file for the writer. The
//! voice orchestrator uses its volumes with its own state lock held.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_persist::Document;
use tokio::sync::watch;

/// Receives every change as the whole document, to queue a disk write.
/// Called with the store's lock held; it must not block or call back into
/// the store.
pub trait ChoicesSink<F>: Send + Sync + 'static {
    /// The choices changed.
    fn choices_changed(&self, file: &F);
}

/// The file and who hears of it.
pub(crate) struct SavedChoices<F> {
    file: Mutex<F>,
    choices: watch::Sender<()>,
    sink: Option<Arc<dyn ChoicesSink<F>>>,
}

impl<F: Default> Default for SavedChoices<F> {
    fn default() -> Self {
        Self::new(F::default(), None)
    }
}

/// Without the choices: they are the user's own.
impl<F> fmt::Debug for SavedChoices<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedChoices")
            .field("saved", &self.sink.is_some())
            .finish_non_exhaustive()
    }
}

impl<F> SavedChoices<F> {
    /// The choices in `file`, saved through `sink`.
    pub(crate) fn new(file: F, sink: Option<Arc<dyn ChoicesSink<F>>>) -> Self {
        Self {
            file: Mutex::new(file),
            choices: watch::Sender::new(()),
            sink,
        }
    }

    pub(crate) fn read(&self) -> MutexGuard<'_, F> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hears of every change that was told on.
    pub(crate) fn subscribe(&self) -> watch::Receiver<()> {
        self.choices.subscribe()
    }
}

impl<F: Document + Clone + PartialEq + 'static> SavedChoices<F> {
    /// Changes the file and saves it when that made a difference; `tell` for a
    /// choice of the user, not for something that was found. A change that
    /// takes the file over its limits is refused as a whole (`None`): the file
    /// would not load again.
    pub(crate) fn change<R>(&self, tell: bool, f: impl FnOnce(&mut F) -> R) -> Option<R> {
        let mut file = self.read();
        let mut next = file.clone();
        let out = f(&mut next);
        if next == *file {
            return Some(out);
        }
        if !next.within_bounds() {
            tracing::warn!(
                file = std::any::type_name::<F>(),
                "too much for a saved file; the change is not kept"
            );
            return None;
        }
        *file = next;
        if let Some(sink) = &self.sink {
            sink.choices_changed(&file);
        }
        if tell {
            self.choices.send_replace(());
        }
        Some(out)
    }
}

/// Puts `item` first in a list that holds the newest first and no more than
/// `max`; the entry that is the `same` goes.
pub(crate) fn to_front<T>(list: &mut Vec<T>, item: T, max: usize, same: impl Fn(&T) -> bool) {
    list.retain(|held| !same(held));
    list.insert(0, item);
    list.truncate(max);
}

#[cfg(test)]
mod tests {
    use owncord_persist::{MAX_TRUSTED_SITES, TrustedSitesFile};

    use super::*;

    #[derive(Default)]
    struct Saved(Mutex<Vec<TrustedSitesFile>>);

    impl ChoicesSink<TrustedSitesFile> for Saved {
        fn choices_changed(&self, file: &TrustedSitesFile) {
            self.0.lock().unwrap().push(file.clone());
        }
    }

    /// Edge case: a file over its limits would not load in the next run, so
    /// what takes it there is not kept, in memory or on disk.
    #[test]
    fn a_change_over_the_limits_is_refused_as_a_whole() {
        let saved = Arc::new(Saved::default());
        let store = SavedChoices::new(TrustedSitesFile::default(), Some(saved.clone() as _));
        let mut heard = store.subscribe();
        let add = |n: usize| {
            store.change(true, |f| {
                f.sites.extend((0..n).map(|i| format!("s{i}.example")));
                n
            })
        };
        assert_eq!(add(2), Some(2));
        heard.mark_unchanged();
        assert_eq!(add(MAX_TRUSTED_SITES), None);
        assert_eq!(add(0), Some(0), "no change is no refusal");
        assert_eq!(store.read().sites.len(), 2);
        assert_eq!(saved.0.lock().unwrap().len(), 1);
        assert!(!heard.has_changed().unwrap(), "nothing to tell");
    }
}
