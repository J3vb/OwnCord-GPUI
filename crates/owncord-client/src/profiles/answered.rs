//! The time a server let its user in, for a session that started before the
//! server was asked (D-563).

use owncord_proto::UserId;

use super::{ProfileError, ProfileStore};

impl ProfileStore {
    /// The server `key` let `user` in at `now`. Nothing changes when it left
    /// the list meanwhile, or is another account's by now.
    pub fn connected(&self, key: &str, user: UserId, now: i64) {
        let _ = self.update(|list| {
            let entry = (list.iter_mut())
                .find(|e| e.key == key && e.accounts.contains(&user))
                .ok_or(ProfileError::Invalid)?;
            entry.last_connected = Some(now);
            // The account used last leaves the list last.
            entry.accounts.retain(|a| *a != user);
            entry.accounts.push(user);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_listed_account_of_a_listed_server_is_connected() {
        let store = ProfileStore::new(None);
        let key = store.add("", "chat.example").unwrap();
        let [a, b, c] = [1, 2, 3].map(|n| UserId::new(n).unwrap());
        for user in [a, b] {
            store
                .remember(&key, "chat.example", "me", Some(user), 5)
                .unwrap();
        }
        store.connected(&key, a, 9);
        let saved = store.list().remove(0);
        assert_eq!(saved.last_connected, Some(9));
        assert_eq!(saved.accounts, [b, a]);

        store.connected(&key, c, 20);
        store.connected("other.example:443", a, 20);
        assert_eq!(store.list(), [saved]);
    }
}
