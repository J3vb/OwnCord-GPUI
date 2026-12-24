//! Which sign-in of a saved server is kept, and whether it is used at launch.

use owncord_persist::MAX_PROFILE_ACCOUNTS;
use owncord_proto::UserId;

use super::{ProfileError, ProfileStore, SavedServer};

impl ProfileStore {
    /// Records whether the sign-in of `user` at the server `key` is still to
    /// be removed from the keychain.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_unremoved(&self, key: &str, user: UserId, left: bool) -> Result<(), ProfileError> {
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.unremoved.retain(|a| *a != user);
            if left {
                if entry.unremoved.len() >= MAX_PROFILE_ACCOUNTS {
                    entry.unremoved.remove(0);
                }
                entry.unremoved.push(user);
            }
            Ok(())
        })
    }

    /// Sets which account's password is remembered for the server `key`
    /// and whether it signs in at launch; Auto connect needs a remembered
    /// password. Returns the account remembered before, so the caller can
    /// remove its password from the keychain when it changed.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        auto_login: bool,
    ) -> Result<Option<UserId>, ProfileError> {
        self.keep_login(key, remembered, false, auto_login)
    }

    /// Keeps only the session of `user` for the server `key`, not the
    /// password: Auto connect is on, and the session goes with it
    /// ([`Self::set_auto_login`]). Returns what [`Self::set_login`] does.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_session_login(
        &self,
        key: &str,
        user: UserId,
    ) -> Result<Option<UserId>, ProfileError> {
        self.keep_login(key, Some(user), true, true)
    }

    fn keep_login(
        &self,
        key: &str,
        remembered: Option<UserId>,
        session_only: bool,
        auto_login: bool,
    ) -> Result<Option<UserId>, ProfileError> {
        let mut before = None;
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            before = entry.remembered;
            entry.remembered = remembered;
            entry.session_only = session_only;
            entry.auto_login = auto_login && remembered.is_some();
            // What is kept now is not to be removed any more.
            entry.unremoved.retain(|a| Some(*a) != remembered);
            Ok(())
        })?;
        Ok(before)
    }

    /// Turns Auto connect on or off for the server `key`; on needs a kept
    /// sign-in. Off, a session kept without its password is not kept any
    /// more. Returns whether it is on now.
    ///
    /// # Errors
    ///
    /// [`ProfileError::Invalid`] when the server is not in the list.
    pub fn set_auto_login(&self, key: &str, on: bool) -> Result<bool, ProfileError> {
        let mut now = false;
        self.update(|list| {
            let entry = list
                .iter_mut()
                .find(|e| e.key == key)
                .ok_or(ProfileError::Invalid)?;
            entry.auto_login = on && entry.remembered.is_some();
            if entry.session_only && !on {
                entry.remembered = None;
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
        (self.read().iter())
            .filter(|s| s.auto_login && s.remembered.is_some())
            .cloned()
            .collect()
    }
}
