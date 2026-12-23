//! The graphics card the app draws and plays video with (D-284): the user's
//! pick, applied at the next start.
//!
//! A card that keeps the app from starting must not do so twice: a file
//! marks a start on a picked card until the first picture is on the screen
//! ([`CardStart::works`]). A start that finds that file goes back to the
//! system's choice. After J3vb/OwnCord `Client/src-tauri/src/gpu_adapter.rs`
//! (AGPL-3.0).

use std::path::PathBuf;
use std::sync::Arc;

use owncord_persist::write_atomic;
pub use owncord_platform::graphics::{CardLuid, GraphicsCard, cards};

use crate::settings::{SettingValue, SettingsStore, registry};

/// Why the picked card is not the one in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardProblem {
    /// It is not in this PC now.
    Missing,
    /// The app did not start on it, so the pick was undone.
    Failed,
}

/// What this start does about the card.
#[derive(Debug, Default)]
pub struct CardStart {
    /// The card to use; `None` leaves it to the system.
    pub card: Option<CardLuid>,
    /// Why it is not the picked one.
    pub problem: Option<CardProblem>,
    marker: Option<PathBuf>,
}

impl CardStart {
    /// Decides on the card before the first window opens. `marker` is the
    /// file that marks a start on a picked card; without one there is no
    /// way back from a card that does not work, so none is used. `cards` is
    /// asked only when there is a pick.
    pub fn plan(
        store: &SettingsStore,
        marker: Option<PathBuf>,
        cards: impl FnOnce() -> Vec<GraphicsCard>,
    ) -> Self {
        let value = store.get(registry::GRAPHICS_CARD);
        let picked = value.as_ref().and_then(SettingValue::as_text);
        let (Some(picked), Some(marker)) = (picked.filter(|p| !p.is_empty()), marker) else {
            return Self::default();
        };
        if marker.exists() {
            tracing::warn!("the last start on the picked graphics card did not finish");
            undo(store);
            remove(&marker);
            return Self {
                problem: Some(CardProblem::Failed),
                ..Self::default()
            };
        }
        let Some(card) = cards().into_iter().find(|c| c.id == *picked) else {
            return Self {
                problem: Some(CardProblem::Missing),
                ..Self::default()
            };
        };
        if let Err(e) = write_atomic(&marker, b"") {
            tracing::warn!(error = %e, "the picked graphics card is not used");
            return Self::default();
        }
        tracing::info!(card = %card.name, "starting on the picked graphics card");
        Self {
            card: Some(card.luid),
            problem: None,
            marker: Some(marker),
        }
    }

    /// No window opens yet, so an app that ends before one says nothing
    /// about the card: the mark goes until [`Self::trying`].
    pub fn not_yet(&self) {
        if let Some(marker) = &self.marker {
            remove(marker);
        }
    }

    /// A window opens now: the start is marked, unless it was already.
    pub fn trying(&self) {
        if let Some(marker) = &self.marker
            && let Err(e) = write_atomic(marker, b"")
        {
            tracing::warn!(error = %e, "the start on the picked graphics card is not marked");
        }
    }

    /// Whether a picked card still has to show that it works.
    #[must_use]
    pub fn is_tried(&self) -> bool {
        self.marker.is_some()
    }

    /// The app is on the screen: the card works.
    pub fn works(&mut self) {
        if let Some(marker) = self.marker.take() {
            remove(&marker);
        }
    }

    /// The app is on the screen, but on another card: the picked one could
    /// not be used.
    pub fn fell_back(&mut self, store: &SettingsStore) {
        undo(store);
        self.card = None;
        self.problem = Some(CardProblem::Failed);
        self.works();
    }
}

/// Leaves the card to the system from the next start on.
fn undo(store: &SettingsStore) {
    let system = SettingValue::Text(Arc::from(""));
    store.set(registry::GRAPHICS_CARD, system).ok();
}

fn remove(marker: &std::path::Path) {
    if let Err(e) = std::fs::remove_file(marker) {
        tracing::warn!(error = %e, "the graphics card's mark was not removed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LUID: CardLuid = CardLuid { high: 0, low: 7 };

    fn pc() -> Vec<GraphicsCard> {
        let card = |id: &str, low| GraphicsCard {
            id: id.into(),
            name: id.into(),
            luid: CardLuid { high: 0, low },
        };
        vec![card("small", 3), card("big", LUID.low)]
    }

    /// Where the mark goes; none is there yet.
    fn marker(name: &str) -> PathBuf {
        let marker =
            std::env::temp_dir().join(format!("oc-card-{name}-{}.try", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        marker
    }

    fn picked(id: &str) -> SettingsStore {
        let store = SettingsStore::new();
        let value = SettingValue::Text(Arc::from(id));
        store.set(registry::GRAPHICS_CARD, value).unwrap();
        store
    }

    #[test]
    fn without_a_pick_the_cards_are_not_read() {
        let marker = marker("none");
        let start = CardStart::plan(&SettingsStore::new(), Some(marker.clone()), || {
            panic!("not asked")
        });
        assert_eq!((start.card, start.problem), (None, None));
        assert!(!marker.exists());
    }

    #[test]
    fn a_picked_card_is_used_again_and_again_while_it_works() {
        let marker = marker("works");
        let store = picked("big");
        for _ in 0..2 {
            let mut start = CardStart::plan(&store, Some(marker.clone()), pc);
            assert_eq!((start.card, start.problem), (Some(LUID), None));
            assert!(marker.exists());
            start.works();
            assert!(!marker.exists());
        }
    }

    /// An app that waits in the tray has not tried the card: its end is no
    /// failure. Once a window opens it is.
    #[test]
    fn a_start_without_a_window_does_not_count_against_the_card() {
        let marker = marker("hidden");
        let store = picked("big");
        let start = CardStart::plan(&store, Some(marker.clone()), pc);
        start.not_yet();
        assert!(!marker.exists());
        let next = CardStart::plan(&store, Some(marker.clone()), pc);
        assert_eq!((next.card, next.problem), (Some(LUID), None));
        next.not_yet();
        next.trying();
        let after = CardStart::plan(&store, Some(marker), pc);
        assert_eq!(after.problem, Some(CardProblem::Failed));
    }

    /// The app never got to the screen: the next start undoes the pick, and
    /// the one after it is an ordinary one.
    #[test]
    fn a_card_that_failed_is_not_tried_again() {
        let marker = marker("failed");
        let store = picked("big");
        drop(CardStart::plan(&store, Some(marker.clone()), pc));
        let next = CardStart::plan(&store, Some(marker.clone()), pc);
        assert_eq!((next.card, next.problem), (None, Some(CardProblem::Failed)));
        assert!(!marker.exists());
        let value = store.get(registry::GRAPHICS_CARD).unwrap();
        assert_eq!(value.as_text(), Some(""));
        let later = CardStart::plan(&store, Some(marker), pc);
        assert_eq!((later.card, later.problem), (None, None));
    }

    /// The window came up on another card: the settings must not go on
    /// showing the picked one as the one in use.
    #[test]
    fn a_card_that_was_passed_over_is_no_longer_picked() {
        let marker = marker("passed");
        let store = picked("big");
        let mut start = CardStart::plan(&store, Some(marker.clone()), pc);
        start.fell_back(&store);
        assert_eq!(
            (start.card, start.problem),
            (None, Some(CardProblem::Failed))
        );
        assert!(!marker.exists());
        let value = store.get(registry::GRAPHICS_CARD).unwrap();
        assert_eq!(value.as_text(), Some(""));
    }

    #[test]
    fn a_card_that_was_taken_out_keeps_the_pick() {
        let marker = marker("gone");
        let store = picked("gone");
        let start = CardStart::plan(&store, Some(marker.clone()), pc);
        assert_eq!(
            (start.card, start.problem),
            (None, Some(CardProblem::Missing))
        );
        assert!(!marker.exists());
        let value = store.get(registry::GRAPHICS_CARD).unwrap();
        assert_eq!(value.as_text(), Some("gone"));
    }

    #[test]
    fn a_card_is_not_used_without_a_way_back() {
        assert_eq!(CardStart::plan(&picked("big"), None, pc).card, None);
        let nowhere = PathBuf::from("/nowhere/at/all/try");
        let start = CardStart::plan(&picked("big"), Some(nowhere), pc);
        assert_eq!(start.card, None);
    }
}
