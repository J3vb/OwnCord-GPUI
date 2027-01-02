//! Whose shared screens the user muted, per server, for the next time those
//! people share.

use std::collections::BTreeMap;

use owncord_persist::MAX_VOLUMES_PER_SERVER;
use owncord_proto::UserId;

use super::{ServerVolumes, about, has_room};

/// Server key to the people whose streams are muted; the one muted longest
/// ago comes first.
type MutedStreams = BTreeMap<String, Vec<i64>>;

/// The streams the current client keeps muted, under our server keys.
pub(super) fn from_current_client(
    prefs: &BTreeMap<String, serde_json::Value>,
    key_of: &impl Fn(&str) -> Option<String>,
) -> MutedStreams {
    let mut found = MutedStreams::new();
    for (name, _) in prefs.iter().filter(|(_, v)| v.as_bool() == Some(true)) {
        if let Some(("userStreamMute", user, key)) = about(name, key_of) {
            found.entry(key).or_default().push(user.get());
        }
    }
    found
}

/// Adds to `ours` who of `from` is not in it, as muted before everyone who
/// is; returns how many were.
pub(super) fn add(ours: &mut MutedStreams, from: &MutedStreams) -> usize {
    let mut taken = 0;
    for (key, theirs) in from {
        if theirs.is_empty() || !has_room(ours, key) {
            continue;
        }
        let ours = ours.entry(key.clone()).or_default();
        let room = MAX_VOLUMES_PER_SERVER.saturating_sub(ours.len());
        let new: Vec<i64> = (theirs.iter().copied())
            .filter(|user| !ours.contains(user))
            .take(room)
            .collect();
        taken += new.len();
        ours.splice(0..0, new);
    }
    taken
}

impl ServerVolumes {
    /// Whether the screen `user` shares was muted.
    #[must_use]
    pub fn stream_muted(&self, user: UserId) -> bool {
        let file = self.store.saved.read();
        (file.muted_streams.get(&*self.server)).is_some_and(|list| list.contains(&user.get()))
    }

    /// Keeps that it is, or no longer. Past the cap the one muted longest
    /// ago goes.
    pub fn set_stream_muted(&self, user: UserId, muted: bool) {
        self.store.saved.change(true, |f| {
            let servers = &mut f.muted_streams;
            let known = |list: &Vec<i64>| list.contains(&user.get());
            if servers.get(&*self.server).is_some_and(known) == muted {
                return;
            }
            if !has_room(servers, &self.server) {
                tracing::warn!("no room to save a mute for another server");
                return;
            }
            let list = servers.entry(self.server.to_string()).or_default();
            list.retain(|known| *known != user.get());
            if muted {
                if list.len() >= MAX_VOLUMES_PER_SERVER {
                    list.remove(0);
                }
                list.push(user.get());
            }
            if list.is_empty() {
                servers.remove(&*self.server);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{PeerSound, PeerVolumeStore};
    use owncord_persist::Document;

    use super::*;

    #[test]
    fn a_muted_stream_is_apart_from_the_voice_and_from_other_servers() {
        let uid = |n: i64| UserId::new(n).unwrap();
        let store = Arc::new(PeerVolumeStore::default());
        let (a, b) = (store.server("a"), store.server("b"));
        a.set_stream_muted(uid(7), true);
        a.set_stream_muted(uid(7), true);
        assert!(a.stream_muted(uid(7)) && !a.stream_muted(uid(8)));
        assert!(!b.stream_muted(uid(7)));
        assert_eq!(a.get(uid(7)), PeerSound::DEFAULT);
        a.set_stream_muted(uid(7), false);
        assert!(!a.stream_muted(uid(7)));
        assert!(
            store.saved.read().muted_streams.is_empty(),
            "nothing left behind"
        );
    }

    /// Edge case: what was muted here stays, also when the list is full.
    #[test]
    fn the_current_clients_muted_streams_come_over() {
        use serde_json::json;

        let uid = |n: i64| UserId::new(n).unwrap();
        let prefs = [
            ("userStreamMute_7:a.example:8443", json!(true)),
            ("userStreamMute_8:a.example:8443", json!(false)),
            ("userStreamMute_9:b.example", json!(true)),
            // No server, and no such person.
            ("userStreamMute_7", json!(true)),
            ("userStreamMute_0:b.example", json!(true)),
        ];
        let prefs = (prefs.into_iter())
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        let found = super::super::from_current_client(&prefs, |h| Some(h.to_owned()));
        let muted = BTreeMap::from([
            ("a.example:8443".to_owned(), vec![7]),
            ("b.example".to_owned(), vec![9]),
        ]);
        assert_eq!(found.muted_streams, muted);
        assert!(found.servers.is_empty() && found.music.is_empty());

        let store = Arc::new(PeerVolumeStore::default());
        let (a, b) = (store.server("a.example:8443"), store.server("b.example"));
        a.set_stream_muted(uid(3), true);
        assert_eq!(store.import(&found), 2);
        assert!(a.stream_muted(uid(3)) && a.stream_muted(uid(7)));
        assert!(b.stream_muted(uid(9)));
        assert_eq!(store.import(&found), 0, "once");

        let max = MAX_VOLUMES_PER_SERVER as i64;
        (10..max + 8).for_each(|user| b.set_stream_muted(uid(user), true));
        let more = MutedStreams::from([("b.example".to_owned(), vec![1, 2, 4])]);
        assert_eq!(add(&mut store.saved.read().muted_streams, &more), 1);
        assert!(b.stream_muted(uid(9)) && !b.stream_muted(uid(2)));
        assert!(store.saved.read().within_bounds());
    }

    #[test]
    fn the_one_muted_longest_ago_goes_first_at_the_cap() {
        let uid = |n: i64| UserId::new(n).unwrap();
        let a = ServerVolumes::in_memory();
        let max = MAX_VOLUMES_PER_SERVER as i64;
        (1..=max + 1).for_each(|user| a.set_stream_muted(uid(user), true));
        assert!(!a.stream_muted(uid(1)) && a.stream_muted(uid(2)));
        assert!(a.store.saved.read().within_bounds());
    }
}
