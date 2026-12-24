//! Whose shared screens the user muted, per server, for the next time those
//! people share.

use owncord_persist::{MAX_VOLUME_SERVER_KEY_BYTES, MAX_VOLUME_SERVERS, MAX_VOLUMES_PER_SERVER};
use owncord_proto::UserId;

use super::ServerVolumes;

impl ServerVolumes {
    /// Whether the screen `user` shares was muted.
    #[must_use]
    pub fn stream_muted(&self, user: UserId) -> bool {
        let file = self.store.lock();
        (file.muted_streams.get(&*self.server)).is_some_and(|list| list.contains(&user.get()))
    }

    /// Keeps that it is, or no longer. Past the cap the one muted longest
    /// ago goes.
    pub fn set_stream_muted(&self, user: UserId, muted: bool) {
        if self.stream_muted(user) == muted {
            return;
        }
        let mut file = self.store.lock();
        let servers = &mut file.muted_streams;
        let room = servers.contains_key(&*self.server)
            || (servers.len() < MAX_VOLUME_SERVERS
                && self.server.len() <= MAX_VOLUME_SERVER_KEY_BYTES);
        if !room {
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
        if let Some(sink) = &self.store.sink {
            sink.volumes_changed(&file);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{PeerSound, PeerVolumeStore};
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
        assert!(store.lock().muted_streams.is_empty(), "nothing left behind");
    }

    #[test]
    fn the_one_muted_longest_ago_goes_first_at_the_cap() {
        let uid = |n: i64| UserId::new(n).unwrap();
        let a = ServerVolumes::in_memory();
        let max = MAX_VOLUMES_PER_SERVER as i64;
        (1..=max + 1).for_each(|user| a.set_stream_muted(uid(user), true));
        assert!(!a.stream_muted(uid(1)) && a.stream_muted(uid(2)));
        assert!(a.store.lock().within_bounds());
    }
}
