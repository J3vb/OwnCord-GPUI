//! What of the tree changed, for what shows only a part of it.

use std::collections::HashMap;

use owncord_client::types::{ChannelId, UserId};

use super::{ChannelTree, VoiceParticipant};
use crate::revision::Revision;

/// The tree's revisions. Who speaks moves neither: that is told ten times a
/// second.
#[derive(Debug, Default)]
pub(super) struct Revisions {
    rows: Revision,
    places: Revision,
}

fn users(people: &[VoiceParticipant]) -> impl Iterator<Item = UserId> {
    people.iter().map(|p| p.user)
}

impl ChannelTree {
    /// Changes with the channels, their groups and their order, and with
    /// what the server lets be done in them.
    pub fn rows_rev(&self) -> Revision {
        self.revs.rows
    }

    /// Changes when somebody joins, leaves or changes a voice channel.
    pub fn places_rev(&self) -> Revision {
        self.revs.places
    }

    /// The channels' rows changed, or something outside the tree did that
    /// they are shown with: the server's policies or its emoji.
    pub(crate) fn rows_changed(&mut self) {
        self.revs.rows.bump();
    }

    /// `next` is about to take the place of the people in voice.
    pub(super) fn note_places(&mut self, next: &HashMap<ChannelId, Vec<VoiceParticipant>>) {
        let same = next.len() == self.voice.len()
            && (next.iter()).all(|(c, p)| users(self.voice_participants(*c)).eq(users(p)));
        if !same {
            self.revs.places.bump();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{ChannelKind, Delta, DeltaKind, Rev, SessionId};

    use super::super::tests::row;
    use super::*;

    fn person(user: i64, speaking: bool) -> VoiceParticipant {
        VoiceParticipant {
            user: UserId::new(user).unwrap(),
            name: Arc::from("Mira"),
            speaking,
            camera: false,
            live: false,
            music: false,
            heard: false,
            doing: None,
            silence: None,
            shield: None,
        }
    }

    /// Who speaks moves neither revision, a join moves the places and a
    /// channel the rows.
    #[test]
    fn speaking_moves_no_revision() {
        let channels = |n: i64| DeltaKind::ChannelTreeChanged {
            channels: (1..=n)
                .map(|id| row(id, "room", ChannelKind::Voice, None, id))
                .collect(),
        };
        let mut tree = ChannelTree::new();
        let apply = |tree: &mut ChannelTree, kind| {
            tree.apply(&Delta {
                session_id: SessionId::new(1).unwrap(),
                rev: Rev(1),
                kind,
            })
        };
        assert!(apply(&mut tree, channels(2)));
        let room = |n| ChannelId::new(n).unwrap();
        assert!(tree.set_voice(HashMap::from([(room(1), vec![person(3, false)])])));
        let before = (tree.rows_rev(), tree.places_rev());
        assert!(tree.set_voice(HashMap::from([(room(1), vec![person(3, true)])])));
        assert_eq!((tree.rows_rev(), tree.places_rev()), before, "speaks");

        let two = vec![person(3, true), person(4, false)];
        assert!(tree.set_voice(HashMap::from([(room(1), two.clone())])));
        assert_eq!(tree.rows_rev(), before.0);
        let joined = tree.places_rev();
        assert_ne!(joined, before.1, "another one joins");
        assert!(tree.set_voice(HashMap::from([(room(2), two)])));
        assert_ne!(tree.places_rev(), joined, "both change the room");

        assert!(apply(&mut tree, channels(3)));
        assert_ne!(tree.rows_rev(), before.0, "a new channel");
    }
}
