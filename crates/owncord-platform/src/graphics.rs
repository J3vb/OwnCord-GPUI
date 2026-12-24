//! The graphics cards of this PC (D-284), for the card the app draws and
//! plays video with. Windows only: elsewhere the list is empty and the
//! system's own choice stands.
//!
//! A card's LUID changes with every start of Windows, so a card is kept by
//! [`GraphicsCard::id`] and its LUID is read again at each start. After
//! J3vb/OwnCord `Client/src-tauri/src/gpu_adapter.rs` (AGPL-3.0).

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

/// What Windows calls a card until it starts again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardLuid {
    /// The high half.
    pub high: i32,
    /// The low half.
    pub low: u32,
}

/// A graphics card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphicsCard {
    /// Vendor, model and name: the same after a restart. Two identical
    /// cards have the same one.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its handle now.
    pub luid: CardLuid,
}

/// The cards, the fastest first as Windows sees it, each id once. May take
/// some tens of milliseconds.
#[must_use]
pub fn cards() -> Vec<GraphicsCard> {
    #[cfg(windows)]
    {
        let mut cards = os::cards().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "the graphics cards were not listed");
            Vec::new()
        });
        let mut seen = std::collections::HashSet::new();
        cards.retain(|c| seen.insert(c.id.clone()));
        cards
    }
    #[cfg(not(windows))]
    Vec::new()
}
