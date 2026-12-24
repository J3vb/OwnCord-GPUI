//! Which sign-in of a saved server is kept, and whether it is used at launch.

use owncord_proto::UserId;

use super::{ProfileError, ProfileStore, SavedServer};
use crate::leftovers::Parts;

impl ProfileStore {
    /// Sets which account's password is remembered for the server `key`
    /// and whether it signs in at launch; Auto connect needs a remembered
    /// password. The login of an account that was kept and is not any more
    /// is to be removed; that of `remembered` stays.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        auto_login: bool,
    ) -> Result<(), ProfileError> {
        self.keep_login(key, remembered, false, auto_login)
    }

    /// Keeps only the session of `user` for the server `key`, not the
    /// password: Auto connect is on, and the session goes with it
    /// ([`Self::set_auto_login`]). Else as [`Self::set_login`].
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_session_login(&self, key: &str, user: UserId) -> Result<(), ProfileError> {
        self.keep_login(key, Some(user), true, true)
    }

    fn keep_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        session_only: bool,
        auto_login: bool,
    ) -> Result<(), ProfileError> {
        self.update_both(|list, leftovers| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            if let Some(before) = entry.remembered {
                leftovers.add(key, before, Parts::LOGIN);
            }
            if let Some(user) = remembered {
                leftovers.drop_parts(key, user, Parts::ALL);
            }
            entry.remembered = remembered;
            entry.session_only = session_only;
            entry.auto_login = auto_login && remembered.is_some();
            Ok(())
        })
    }

    /// Turns Auto connect on or off for the server `key`; on needs a kept
    /// sign-in. Off, a session kept without its password is to be removed.
    /// Returns whether it is on now.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_auto_login(&self, key: &str, on: bool) -> Result<bool, ProfileError> {
        let mut now = false;
        self.update_both(|list, leftovers| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.auto_login = on && entry.remembered.is_some();
            if entry.session_only && !on {
                if let Some(user) = entry.remembered.take() {
                    leftovers.add(key, user, Parts::LOGIN);
                }
                entry.session_only = false;
            }
            now = entry.auto_login;
            Ok(())
        })?;
        Ok(now)
    }

    /// The servers to sign in to at launch, in list order.
    #[must_use]
    pub fn auto_logins(&self) -> Vec<SavedServer> {
        (self.read().servers.iter())
            .filter(|s| s.auto_login && s.remembered.is_some())
            .cloned()
            .collect()
    }
}
