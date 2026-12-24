//! The link preview cards of a message and which frames may replace them.

use owncord_proto::payloads::LinkPreview;
use std::sync::Arc;

/// A message's link cards and the message version they stand for
/// (protocol.md "message_link_previews"). A history row carries the
/// message's own version, so a frame built for an older text is dropped even
/// when the row has no cards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkCards {
    /// The `content_version` (`edited_at`, else `timestamp`); empty for an
    /// echo. Plain string order is time order.
    pub version: Arc<str>,
    /// The cards, at most five.
    pub cards: Arc<[LinkPreview]>,
}

impl LinkCards {
    /// Takes `cards` built for `version` unless the cards held stand for a
    /// newer version; an equal version replaces (two edits in one second
    /// share it, and the later frame is the newer state).
    pub fn offer(&mut self, version: &str, cards: &[LinkPreview]) -> CardOffer {
        if version < &*self.version {
            return CardOffer::Refused;
        }
        let changed = *self.cards != *cards;
        let newer = &*self.version != version;
        if newer {
            self.version = Arc::from(version);
        }
        if changed {
            self.cards = cards.into();
            CardOffer::Changed
        } else if newer {
            CardOffer::VersionOnly
        } else {
            CardOffer::Same
        }
    }
}

/// What [`LinkCards::offer`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardOffer {
    /// The cards held stand for a newer version: nothing changed.
    Refused,
    /// Same version and cards: nothing changed.
    Same,
    /// Only the version moved on: keep the row, the cards drawn stay.
    VersionOnly,
    /// The cards changed: keep the row and redraw it.
    Changed,
}

impl CardOffer {
    /// Whether the row changed and must be stored.
    pub fn stored(self) -> bool {
        matches!(self, Self::VersionOnly | Self::Changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::tests::row;

    /// Older frames lose, equal and newer ones replace, and a row without
    /// cards still drops a frame built for an older text.
    #[test]
    fn link_cards_take_only_frames_at_least_as_new() {
        let card = |t: &str| {
            let r = row(&format!(
                r#","link_previews":[{{"url":"https://e.example/","title":"{t}"}}]"#
            ));
            r.link_cards.cards[0].clone()
        };
        let mut held = LinkCards {
            version: Arc::from("2026-01-01 00:00:02"),
            cards: Arc::from([]),
        };
        assert_eq!(
            held.offer("2026-01-01 00:00:01", &[card("old")]),
            CardOffer::Refused
        );
        assert!(held.cards.is_empty());
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("same")]),
            CardOffer::Changed
        );
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("later frame")]),
            CardOffer::Changed
        );
        assert_eq!(held.cards[0].title.as_deref(), Some("later frame"));
        assert_eq!(
            held.offer("2026-01-01 00:00:02", &[card("later frame")]),
            CardOffer::Same
        );
        assert_eq!(held.offer("2026-01-01 00:00:03", &[]), CardOffer::Changed);
        assert!(held.cards.is_empty());
        assert_eq!(&*held.version, "2026-01-01 00:00:03");
        assert_eq!(
            held.offer("2026-01-01 00:00:04", &[]),
            CardOffer::VersionOnly
        );
        assert_eq!(&*held.version, "2026-01-01 00:00:04");
        assert_eq!(
            held.offer("2026-01-01 00:00:03", &[card("stale")]),
            CardOffer::Refused
        );
        assert!(held.cards.is_empty());
    }
}
