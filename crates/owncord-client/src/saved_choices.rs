//! What the user chose on one subject, kept in a file of its own: every change
//! is saved, and the ones the user made are told on. For the games
//! ([`crate::games`]) and the media players ([`crate::players`]).

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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

impl<F: fmt::Debug> fmt::Debug for SavedChoices<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SavedChoices")
            .field("file", &*self.read())
            .field("saved", &self.sink.is_some())
            .finish()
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

impl<F: Clone + PartialEq + 'static> SavedChoices<F> {
    /// Changes the file and saves it when that made a difference; `tell` for a
    /// choice of the user, not for something that was found.
    pub(crate) fn change<R>(&self, tell: bool, f: impl FnOnce(&mut F) -> R) -> R {
        let mut file = self.read();
        let before = file.clone();
        let out = f(&mut file);
        if *file != before {
            if let Some(sink) = &self.sink {
                sink.choices_changed(&file);
            }
            if tell {
                self.choices.send_replace(());
            }
        }
        out
    }
}

/// Puts `item` first in a list that holds the newest first and no more than
/// `max`; the entry that is the `same` goes.
pub(crate) fn to_front<T>(list: &mut Vec<T>, item: T, max: usize, same: impl Fn(&T) -> bool) {
    list.retain(|held| !same(held));
    list.insert(0, item);
    list.truncate(max);
}
