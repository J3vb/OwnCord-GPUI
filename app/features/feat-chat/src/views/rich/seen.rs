//! Whether the names in messages changed since they were last looked at.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use gpui::App;
use owncord_client::types::{SessionId, UserId};
use owncord_viewmodel::{Revision, ViewModels};

use super::{NameIndex, me, signed_in};

/// The names an index was built with, or some rows measured.
#[derive(Debug, Default, Clone)]
pub(crate) struct SeenNames {
    /// What moves when a name does, and with less than that too.
    pub(super) revs: Cell<Option<Revs>>,
    hash: Cell<u64>,
    /// The same for the threads and direct messages, which change more often
    /// than the rest.
    place_revs: Cell<Option<PlaceRevs>>,
    places: Cell<u64>,
}

/// The viewer, the revisions of the members and of the channels (with the
/// emoji), and a hash of the servers signed in to.
pub(super) type Revs = (Option<UserId>, Revision, Revision, u64);

/// The server on screen, and the revisions of its threads and direct
/// messages.
type PlaceRevs = (Option<SessionId>, Revision, Revision);

impl SeenNames {
    /// The names as they are.
    pub(crate) fn now(m: &ViewModels, cx: &App) -> Self {
        let seen = Self::default();
        seen.moved(m, cx);
        seen
    }

    /// Whether a name changed since the last time this was asked. Who is
    /// present and who speaks come several times a second and move no
    /// revision, so only what is left has every name looked at.
    pub(crate) fn moved(&self, m: &ViewModels, cx: &App) -> bool {
        let names = self.names_moved(m, cx);
        self.places_moved(m, cx) || names
    }

    fn places_moved(&self, m: &ViewModels, cx: &App) -> bool {
        let session = m.shown_tree().read(cx).session();
        let threads = session.map(|s| m.threads.read(cx).rev(s));
        let direct = session.map(|s| m.direct.read(cx).people_rev(s));
        let (threads, direct) = (threads.unwrap_or_default(), direct.unwrap_or_default());
        let revs = Some((session, threads, direct));
        if self.place_revs.replace(revs) == revs {
            debug_assert_eq!(self.places.get(), NameIndex::places(m, cx));
            return false;
        }
        let places = NameIndex::places(m, cx);
        self.places.replace(places) != places
    }

    fn names_moved(&self, m: &ViewModels, cx: &App) -> bool {
        let mut servers = DefaultHasher::new();
        signed_in(m, cx).for_each(|key| key.hash(&mut servers));
        let revs = Some((
            me(m, cx),
            m.shown_members().read(cx).rows_rev(),
            m.shown_tree().read(cx).rows_rev(),
            servers.finish(),
        ));
        if self.revs.replace(revs) == revs {
            debug_assert_eq!(self.hash.get(), NameIndex::fingerprint(m, cx));
            return false;
        }
        let hash = NameIndex::fingerprint(m, cx);
        self.hash.replace(hash) != hash
    }
}
