//! Takes over what the user chose in the current client: to them all of it
//! is settings.

use owncord_persist::{GamesFile, PeerVolumeFile, PlayersFile};

use super::{Found, ImportTarget, import_settings};
use crate::settings::registry;

/// What came of it.
#[derive(Default)]
pub(super) struct ChoicesTaken {
    /// How many choices were taken over.
    pub(super) taken: usize,
    /// Some stayed behind: the file here they belong in is not saved this
    /// run.
    pub(super) left: bool,
}

impl ChoicesTaken {
    /// Counts what `take` says for a part that has something to take, unless
    /// its own file is `blocked`.
    fn part(&mut self, found: bool, blocked: bool, take: impl FnOnce() -> usize) {
        if !found {
            return;
        }
        if blocked {
            self.left = true;
        } else {
            self.taken += take();
        }
    }
}

impl ImportTarget {
    pub(super) fn take_choices(&self, found: &Found) -> ChoicesTaken {
        let mut out = ChoicesTaken::default();
        // Before the settings: a built-in theme chosen here stays on.
        let chosen = (self.settings.as_ref()).is_some_and(|s| s.is_set(registry::THEME));
        out.part(!found.themes.themes.is_empty(), self.themes_blocked, || {
            self.themes.take(&found.themes, !chosen)
        });
        if let Some(store) = &self.settings {
            out.part(!found.settings.is_empty(), self.settings_blocked, || {
                import_settings(store, &found.settings)
            });
        }
        out.part(
            !found.notify.servers.is_empty(),
            self.notify_blocked,
            || self.notify.import(&found.notify),
        );
        out.part(
            found.volumes != PeerVolumeFile::default(),
            self.volumes_blocked,
            || self.volumes.import(&found.volumes),
        );
        out.part(!found.trusted_sites.is_empty(), self.sites_blocked, || {
            self.trusted_sites.import(&found.trusted_sites)
        });
        out.part(
            found.games != GamesFile::default(),
            self.games_blocked,
            || self.games.import(&found.games),
        );
        out.part(
            found.players != PlayersFile::default(),
            self.players_blocked,
            || self.players.import(&found.players),
        );
        out
    }
}
