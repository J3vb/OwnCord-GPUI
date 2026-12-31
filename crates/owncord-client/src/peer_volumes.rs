//! How loud this device plays each person in a call, and the music they
//! share, per server, saved in `<config>/peer_volumes.json` (D-252).
//!
//! The store's one lock is a leaf: nothing is locked, awaited or called back
//! under it except the sink, which only leaves the newest file for the
//! writer. The voice orchestrator uses it with its state lock held.
//!
//! [`from_current_client`] reads what J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/voice/audioVolumePrefs.ts` saves.

mod streams;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use owncord_persist::{
    MAX_VOLUME_SERVER_KEY_BYTES, MAX_VOLUME_SERVERS, MAX_VOLUMES_PER_SERVER, PeerVolumeFile,
    SavedVolume, SavedVolumes,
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

    /// Whether nothing is heard.
    #[must_use]
    pub fn silent(self) -> bool {
        self.heard().percent() == 0
    }

    /// The same with the mute as told; the end of one at volume 0 brings the
    /// default volume back.
    #[must_use]
    pub fn mute(self, muted: bool) -> Self {
        let volume = if !muted && self.volume.percent() == 0 {
            PeerVolume::DEFAULT
        } else {
            self.volume
        };
        Self { volume, muted }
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
        let forgotten = [
            file.servers.remove(server).is_some(),
            file.music.remove(server).is_some(),
            file.muted_streams.remove(server).is_some(),
        ];
        if forgotten.contains(&true)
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
        let taken = add(&mut file.servers, &from.servers)
            + add(&mut file.music, &from.music)
            + streams::add(&mut file.muted_streams, &from.muted_streams);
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

/// Adds to `ours` who of `from` is not in it, as set before everyone who is;
/// returns how many were.
fn add(ours: &mut SavedVolumes, from: &SavedVolumes) -> usize {
    let mut taken = 0;
    for (key, theirs) in from {
        if theirs.is_empty() || !has_room(ours, key) {
            continue;
        }
        let ours = ours.entry(key.clone()).or_default();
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
    taken
}

/// Whether `volumes` can hold the server `key`.
fn has_room<T>(volumes: &BTreeMap<String, T>, key: &str) -> bool {
    volumes.contains_key(key)
        || (volumes.len() < MAX_VOLUME_SERVERS && key.len() <= MAX_VOLUME_SERVER_KEY_BYTES)
}

/// What an entry `<kind>_<user>:<host>` of the current client is about: its
/// kind, the person, and our key of the server.
fn about<'a>(
    name: &'a str,
    key_of: &impl Fn(&str) -> Option<String>,
) -> Option<(&'a str, UserId, String)> {
    // The host may hold colons itself: a port, an IPv6 address.
    let (what, host) = name.split_once(':')?;
    let (kind, user) = what.split_once('_')?;
    Some((
        kind,
        user.parse().ok().and_then(UserId::new)?,
        key_of(host)?,
    ))
}

/// The volumes and mutes per person the current client saved
/// (`userVolume_<user>:<host>` and `userLocalMute_<user>:<host>`, for their
/// music `userMusicVolume_` and `userMusicMute_`, and `userStreamMute_` for
/// what they share; `prefs` by key without its prefix) under our server keys;
/// `key_of` names a host's.
/// Left out: malformed entries, and those from before that client saved the
/// host, as nothing says which server their user id is from.
#[must_use]
pub fn from_current_client(
    prefs: &BTreeMap<String, serde_json::Value>,
    key_of: impl Fn(&str) -> Option<String>,
) -> PeerVolumeFile {
    type Found = BTreeMap<String, BTreeMap<i64, PeerSound>>;
    let (mut voices, mut music) = (Found::new(), Found::new());
    for (name, value) in prefs {
        let Some((kind, user, key)) = about(name, &key_of) else {
            continue;
        };
        let (found, volume) = match kind {
            "userVolume" => (&mut voices, value.as_f64().map(percent)),
            "userLocalMute" => (&mut voices, None),
            // It plays music no louder than it was sent.
            "userMusicVolume" => (&mut music, value.as_f64().map(|v| percent(v.min(100.0)))),
            "userMusicMute" => (&mut music, None),
            _ => continue,
        };
        let muted = kind.ends_with("Mute") && value.as_bool() == Some(true);
        if volume.is_none() && !muted {
            continue;
        }
        let person = found
            .entry(key)
            .or_default()
            .entry(user.get())
            .or_insert(PeerSound::DEFAULT);
        person.volume = volume.unwrap_or(person.volume);
        person.muted |= muted;
    }
    let changed = |found: Found| {
        let servers = found.into_iter().map(|(key, people)| {
            let people = people
                .into_iter()
                .filter(|(_, s)| *s != PeerSound::DEFAULT)
                .map(|(user, s)| saved(user, s))
                .collect::<Vec<_>>();
            (key, people)
        });
        servers.filter(|(_, people)| !people.is_empty()).collect()
    };
    PeerVolumeFile {
        servers: changed(voices),
        music: changed(music),
        muted_streams: streams::from_current_client(prefs, &key_of),
    }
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

fn saved(user: i64, sound: PeerSound) -> SavedVolume {
    SavedVolume {
        user,
        percent: sound.volume.percent(),
        muted: sound.muted,
    }
}

/// How `user` plays in `volumes` on `server`.
fn find(volumes: &SavedVolumes, server: &str, user: UserId) -> PeerSound {
    volumes
        .get(server)
        .and_then(|list| list.iter().find(|v| v.user == user.get()))
        .map_or(PeerSound::DEFAULT, sound)
}

/// Sets how `user` plays in `volumes` on `server`; `false` when nothing was
/// done.
fn put(volumes: &mut SavedVolumes, server: &str, user: UserId, sound: PeerSound) -> bool {
    if sound == PeerSound::DEFAULT {
        let Some(list) = volumes.get_mut(server) else {
            return false;
        };
        list.retain(|v| v.user != user.get());
        if list.is_empty() {
            volumes.remove(server);
        }
        return true;
    }
    if !has_room(volumes, server) {
        tracing::warn!("no room to save a volume for another server");
        return false;
    }
    let list = volumes.entry(server.to_owned()).or_default();
    list.retain(|v| v.user != user.get());
    if list.len() >= MAX_VOLUMES_PER_SERVER {
        list.remove(0);
    }
    list.push(saved(user.get(), sound));
    true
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
        find(&self.store.lock().servers, &self.server, user)
    }

    /// How the music `user` shares plays.
    #[must_use]
    pub fn music(&self, user: UserId) -> PeerSound {
        find(&self.store.lock().music, &self.server, user)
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
        self.change(|file| put(&mut file.servers, &self.server, user, sound));
    }

    /// Sets how the music `user` shares plays, as [`Self::set`].
    pub fn set_music(&self, user: UserId, sound: PeerSound) {
        self.change(|file| put(&mut file.music, &self.server, user, sound));
    }

    fn change(&self, change: impl FnOnce(&mut PeerVolumeFile) -> bool) {
        let mut file = self.store.lock();
        if change(&mut file)
            && let Some(sink) = &self.store.sink
        {
            sink.volumes_changed(&file);
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_persist::Document;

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
            ("userVolume_7:bad host", json!(20)),
            // Their music has a volume of its own, never above 100 there.
            ("userMusicVolume_7:a.example:8443", json!(15)),
            ("userMusicMute_7:a.example:8443", json!(true)),
            ("userMusicVolume_12:a.example:8443", json!(130)),
            ("userMusicMute_13:a.example:8443", json!(true)),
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
        assert_eq!(
            found.music,
            BTreeMap::from([(
                "a.example:8443".to_owned(),
                vec![one(7, 15, true), one(13, 100, true)]
            )])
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
                ..PeerVolumeFile::default()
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
    fn music_has_a_volume_of_its_own() {
        let store = Arc::new(PeerVolumeStore::default());
        let a = store.server("a");
        a.set_music(uid(7), at(15));
        assert_eq!((a.get(uid(7)), a.music(uid(7))), (at(100), at(15)));
        assert!(a.all().is_empty(), "nobody's voice changes");
        let theirs = vec![saved(7, at(80)), saved(8, at(30))];
        let theirs = PeerVolumeFile {
            music: BTreeMap::from([("a".to_owned(), theirs)]),
            ..PeerVolumeFile::default()
        };
        assert_eq!(store.import(&theirs), 1);
        assert_eq!((a.music(uid(7)), a.music(uid(8))), (at(15), at(30)));
        a.set_music(uid(8), PeerSound::DEFAULT);
        a.set_music(uid(7), PeerSound::DEFAULT);
        assert!(store.lock().music.is_empty(), "nothing left behind");
    }

    #[test]
    fn a_removed_server_leaves_nothing_behind() {
        struct Saved(Mutex<Vec<PeerVolumeFile>>);
        impl PeerVolumeSink for Saved {
            fn volumes_changed(&self, file: &PeerVolumeFile) {
                self.0.lock().unwrap().push(file.clone());
            }
        }
        let kinds: [fn(&ServerVolumes); 3] = [
            |v| v.set(uid(7), at(40)),
            |v| v.set_music(uid(7), at(15)),
            |v| v.set_stream_muted(uid(7), true),
        ];
        for set in kinds {
            let sink = Arc::new(Saved(Mutex::default()));
            let store = Arc::new(PeerVolumeStore::new(
                PeerVolumeFile::default(),
                Some(sink.clone()),
            ));
            set(&store.server("b"));
            let others = store.lock().clone();
            set(&store.server("a"));
            store.forget_server("a");
            assert_eq!(*store.lock(), others);
            assert_eq!(sink.0.lock().unwrap().last(), Some(&others), "saved too");
            let writes = sink.0.lock().unwrap().len();
            store.forget_server("a");
            assert_eq!(sink.0.lock().unwrap().len(), writes, "nothing to forget");
        }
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
