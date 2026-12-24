//! What a session keeps of messages and drafts that were not sent.

use super::*;

impl ClientHandle {
    /// Opens the account's kept unsent text, waiting at most
    /// [`ClientTimings::identity`] for the keychain; without it the session
    /// runs and keeps nothing.
    pub(super) async fn open_unsent(&self, account: Option<&AccountData>) -> Option<UnsentStore> {
        let account = account?;
        let folder = account.warm.clone()?;
        let open = UnsentStore::open(
            folder,
            &account.keychain,
            account.user,
            &account.host,
            self.inner.unwritten.clone(),
        );
        match tokio::time::timeout(self.inner.timings.identity, open).await {
            Ok(store) => store,
            Err(_) => {
                tracing::warn!("the keychain is slow; unsent messages are not kept this time");
                None
            }
        }
    }

    /// Why the unsent text the last run left for the account of `session`
    /// did not come back.
    pub(crate) fn unsent_trouble(&self, session: SessionId) -> Option<UnsentTrouble> {
        let registry = lock(&self.inner.registry);
        let entry = registry.sessions.get(&session)?;
        entry.unsent.as_ref()?.trouble()
    }

    /// Whether messages and drafts an account did not send yet can't be
    /// written to their file. They are tried again until they are.
    #[must_use]
    pub fn unsent_unwritten(&self) -> watch::Receiver<bool> {
        self.inner.unwritten.subscribe()
    }
}
