//! How loud this device plays each person in a call, per server, saved in
//! `<config>/peer_volumes.json` (D-252).
//!
//! The store's one lock is a leaf: nothing is locked, awaited or called back
//! under it except the sink, which only leaves the newest file for the
//! writer. The voice orchestrator uses it with its state lock held.
//!
//! [`from_current_client`] reads what J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/voice/audioVolumePrefs.ts` saves.

use std::collections::BTreeMap;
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

    /// Drops how the people of `server` play: the user removed it.
    pub fn forget_server(&self, server: &str) {
        let mut file = self.lock();
        if file.servers.remove(server).is_some()
            && let Some(sink) = &self.sink
        {
            sink.volumes_changed(&file);
        }
    }

    /// Takes over how people play whom the user changed nothing for here;
    /// they count as set before everyone who is here. Returns how many were
    /// taken.
    pub fn import(&self, from: &PeerVolumeFile) -> usize {
        let mut file = self.lock();
        let mut taken = 0;
        for (key, theirs) in &from.servers {
            let known = file.servers.contains_key(key);
            if theirs.is_empty()
                || (!known
                    && (file.servers.len() >= MAX_VOLUME_SERVERS
                        || key.len() > MAX_VOLUME_SERVER_KEY_BYTES))
            {
                continue;
            }
            let ours = file.servers.entry(key.clone()).or_default();
            let room = MAX_VOLUMES_PER_SERVER.saturating_sub(ours.len());
            let new: Vec<SavedVolume> = theirs
                .iter()
                .filter(|t| ours.iter().all(|o| o.user != t.user))
                .take(room)
                .copied()
                .collect();
            taken += new.len();
            ours.splice(0..0, new);
        }
        if let (Some(sink), true) = (&self.sink, taken > 0) {
            sink.volumes_changed(&file);
        }
        taken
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

/// The volumes and mutes per person the current client saved
/// (`userVolume_<user>:<host>` and `userLocalMute_<user>:<host>`, `prefs` by
/// key without its prefix) under our server keys; `key_of` names a host's.
/// Left out: malformed entries, and those from before that client saved the
/// host, as nothing says which server their user id is from.
#[must_use]
pub fn from_current_client(
    prefs: &BTreeMap<String, serde_json::Value>,
    key_of: impl Fn(&str) -> Option<String>,
) -> PeerVolumeFile {
    let mut found: BTreeMap<String, BTreeMap<i64, PeerSound>> = BTreeMap::new();
    for (name, value) in prefs {
        // The host may hold colons itself: a port, an IPv6 address.
        let Some((what, host)) = name.split_once(':') else {
            continue;
        };
        let Some((kind, user)) = what.split_once('_') else {
            continue;
        };
        let volume = match kind {
            "userVolume" => value.as_f64().map(percent),
            _ => None,
        };
        let muted = kind == "userLocalMute" && value.as_bool() == Some(true);
        if volume.is_none() && !muted {
            continue;
        }
        let user = user.parse().ok().and_then(UserId::new);
        let (Some(user), Some(key)) = (user, key_of(host)) else {
            continue;
        };
        let person = found
            .entry(key)
            .or_default()
            .entry(user.get())
            .or_insert(PeerSound::DEFAULT);
        person.volume = volume.unwrap_or(person.volume);
        person.muted |= muted;
    }
    let servers = found
        .into_iter()
        .map(|(key, people)| {
            let changed = people
                .into_iter()
                .filter(|(_, s)| *s != PeerSound::DEFAULT)
                .map(|(user, s)| SavedVolume {
                    user,
                    percent: s.volume.percent(),
                    muted: s.muted,
                })
                .collect::<Vec<_>>();
            (key, changed)
        })
        .filter(|(_, people)| !people.is_empty())
        .collect();
    PeerVolumeFile { servers }
}

/// A saved volume, clamped like the current client clamps it.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to 0..=200"
)]
fn percent(v: f64) -> PeerVolume {
    PeerVolume::new(v.clamp(0.0, 200.0).round() as u16)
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

    /// The key of the server they are of.
    pub(crate) fn key(&self) -> Arc<str> {
        self.server.clone()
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
    fn the_current_clients_volumes_come_over_per_server() {
        use serde_json::json;
        let prefs = [
            ("userVolume_7:a.example:8443", json!(40)),
            ("userLocalMute_7:a.example:8443", json!(true)),
            ("userVolume_8:a.example:8443", json!(250.4)),
            ("userLocalMute_9:a.example:8443", json!(true)),
            ("userVolume_7:[::1]:8443", json!(0)),
            // As everyone plays, so nothing to keep.
            ("userVolume_10:a.example:8443", json!(100)),
            ("userLocalMute_10:a.example:8443", json!(false)),
            // No server, no such person, not a volume, not ours.
            ("userVolume_7", json!(20)),
            ("userVolume_0:a.example:8443", json!(20)),
            ("userVolume_x:a.example:8443", json!(20)),
            ("userVolume_11:a.example:8443", json!("20")),
            ("userMusicVolume_12:a.example:8443", json!(20)),
            ("userVolume_7:bad host", json!(20)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let found = from_current_client(&prefs, |h| (h != "bad host").then(|| h.to_owned()));
        let one = |user, percent, muted| SavedVolume {
            user,
            percent,
            muted,
        };
        assert_eq!(
            found.servers,
            BTreeMap::from([
                ("[::1]:8443".to_owned(), vec![one(7, 0, false)]),
                (
                    "a.example:8443".to_owned(),
                    vec![one(7, 40, true), one(8, 200, false), one(9, 100, true)]
                ),
            ])
        );
    }

    /// Edge case: what the user set here stays, also in a full list.
    #[test]
    fn an_import_only_adds_people_not_set_here() {
        let theirs = |users: std::ops::RangeInclusive<i64>| {
            let list = users.map(|user| SavedVolume {
                user,
                percent: 20,
                muted: false,
            });
            PeerVolumeFile {
                servers: BTreeMap::from([("a".to_owned(), list.collect())]),
            }
        };
        let store = Arc::new(PeerVolumeStore::default());
        let a = store.server("a");
        a.set(uid(2), at(60));
        assert_eq!(store.import(&theirs(1..=3)), 2);
        let heard = |user| a.get(uid(user)).volume.percent();
        assert_eq!([heard(1), heard(2), heard(3)], [20, 60, 20]);
        assert_eq!(store.import(&theirs(1..=3)), 0, "once");

        let max = MAX_VOLUMES_PER_SERVER as i64;
        assert_eq!(
            store.import(&theirs(1..=2 * max)),
            MAX_VOLUMES_PER_SERVER - 3
        );
        assert_eq!(heard(2), 60);
        assert!(store.lock().within_bounds());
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
