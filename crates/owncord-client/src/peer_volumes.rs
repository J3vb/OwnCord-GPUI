//! How loud this device plays each person in a call, per server, saved in
//! `<config>/peer_volumes.json` (D-252).
//!
//! The store's one lock is a leaf: nothing is locked, awaited or called back
//! under it except the sink, which only leaves the newest file for the
//! writer. The voice orchestrator uses it with its state lock held.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_persist::{
    MAX_VOLUME_SERVER_KEY_BYTES, MAX_VOLUME_SERVERS, MAX_VOLUMES_PER_SERVER, PeerVolumeFile,
    SavedVolume,
};
use owncord_proto::UserId;
use owncord_voice_api::PeerVolume;

/// How this device plays one person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerSound {
    /// The volume picked for them; kept while they are muted.
    pub volume: PeerVolume,
    /// Muted on this device only.
    pub muted: bool,
}

impl PeerSound {
    /// Everyone's before it is changed.
    pub const DEFAULT: Self = Self {
        volume: PeerVolume::DEFAULT,
        muted: false,
    };

    /// The volume they play at.
    #[must_use]
    pub fn heard(self) -> PeerVolume {
        if self.muted {
            PeerVolume::new(0)
        } else {
            self.volume
        }
    }
}

impl From<PeerVolume> for PeerSound {
    fn from(volume: PeerVolume) -> Self {
        Self {
            volume,
            muted: false,
        }
    }
}

/// Told the whole file after each change; must not wait.
pub trait PeerVolumeSink: Send + Sync {
    /// The volumes as they are now.
    fn volumes_changed(&self, file: &PeerVolumeFile);
}

/// The saved volumes of every server.
#[derive(Default)]
pub struct PeerVolumeStore {
    file: Mutex<PeerVolumeFile>,
    sink: Option<Arc<dyn PeerVolumeSink>>,
}

impl std::fmt::Debug for PeerVolumeStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeerVolumeStore").finish_non_exhaustive()
    }
}

impl PeerVolumeStore {
    /// A store of `file`; without a sink it lasts for this run only.
    #[must_use]
    pub fn new(file: PeerVolumeFile, sink: Option<Arc<dyn PeerVolumeSink>>) -> Self {
        Self {
            file: Mutex::new(file),
            sink,
        }
    }

    fn lock(&self) -> MutexGuard<'_, PeerVolumeFile> {
        self.file.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The volumes of the server with this key.
    #[must_use]
    pub fn server(self: &Arc<Self>, key: &str) -> ServerVolumes {
        ServerVolumes {
            store: Arc::clone(self),
            server: Arc::from(key),
        }
    }
}

fn sound(v: &SavedVolume) -> PeerSound {
    PeerSound {
        volume: PeerVolume::new(v.percent),
        muted: v.muted,
    }
}

/// The saved volumes of one server.
#[derive(Debug, Clone)]
pub struct ServerVolumes {
    store: Arc<PeerVolumeStore>,
    server: Arc<str>,
}

impl ServerVolumes {
    /// Volumes that are not saved.
    #[must_use]
    pub fn in_memory() -> Self {
        Arc::new(PeerVolumeStore::default()).server("")
    }

    /// How `user` plays.
    #[must_use]
    pub fn get(&self, user: UserId) -> PeerSound {
        self.store
            .lock()
            .servers
            .get(&*self.server)
            .and_then(|list| list.iter().find(|v| v.user == user.get()))
            .map_or(PeerSound::DEFAULT, sound)
    }

    /// The volume everyone plays at who is not at the default.
    #[must_use]
    pub fn all(&self) -> Arc<[(UserId, PeerVolume)]> {
        self.store
            .lock()
            .servers
            .get(&*self.server)
            .into_iter()
            .flatten()
            .filter_map(|v| Some((UserId::new(v.user)?, sound(v).heard())))
            .collect()
    }

    /// Sets how `user` plays; the default is not kept. Past the cap the one
    /// set longest ago goes.
    pub fn set(&self, user: UserId, sound: PeerSound) {
        let mut file = self.store.lock();
        let known = file.servers.contains_key(&*self.server);
        if sound == PeerSound::DEFAULT {
            let Some(list) = file.servers.get_mut(&*self.server) else {
                return;
            };
            list.retain(|v| v.user != user.get());
            if list.is_empty() {
                file.servers.remove(&*self.server);
            }
        } else {
            if !known
                && (file.servers.len() >= MAX_VOLUME_SERVERS
                    || self.server.len() > MAX_VOLUME_SERVER_KEY_BYTES)
            {
                tracing::warn!("no room to save a volume for another server");
                return;
            }
            let list = file.servers.entry(self.server.to_string()).or_default();
            list.retain(|v| v.user != user.get());
            if list.len() >= MAX_VOLUMES_PER_SERVER {
                list.remove(0);
            }
            list.push(SavedVolume {
                user: user.get(),
                percent: sound.volume.percent(),
                muted: sound.muted,
            });
        }
        if let Some(sink) = &self.store.sink {
            sink.volumes_changed(&file);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn at(percent: u16) -> PeerSound {
        PeerVolume::new(percent).into()
    }

    #[test]
    fn a_mute_keeps_the_volume_and_plays_nothing() {
        let a = ServerVolumes::in_memory();
        let muted = PeerSound {
            muted: true,
            ..PeerSound::DEFAULT
        };
        a.set(uid(7), muted);
        assert_eq!(a.get(uid(7)), muted, "kept at the default volume too");
        assert_eq!(*a.all(), [(uid(7), PeerVolume::new(0))]);
    }

    #[test]
    fn volumes_are_per_server_and_the_default_is_not_kept() {
        let store = Arc::new(PeerVolumeStore::default());
        let (a, b) = (store.server("a"), store.server("b"));
        a.set(uid(7), at(40));
        assert_eq!(a.get(uid(7)).volume.percent(), 40);
        assert_eq!(b.get(uid(7)), PeerSound::DEFAULT);
        a.set(uid(7), PeerSound::DEFAULT);
        assert!(a.all().is_empty());
        assert!(store.lock().servers.is_empty(), "nothing left behind");
    }

    #[test]
    fn the_one_set_longest_ago_goes_first_at_the_cap() {
        let a = ServerVolumes::in_memory();
        let max = MAX_VOLUMES_PER_SERVER as i64;
        for user in 1..=max {
            a.set(uid(user), at(50));
        }
        // Set again: now the newest.
        a.set(uid(1), at(60));
        a.set(uid(max + 1), at(50));
        assert_eq!(a.all().len(), MAX_VOLUMES_PER_SERVER);
        assert_eq!(a.get(uid(1)).volume.percent(), 60);
        assert_eq!(a.get(uid(2)), PeerSound::DEFAULT);
    }
}
