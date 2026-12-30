//! Where a session's downloads come from: the [`crate::downloads::FileSaver`]
//! the file cards use.

use super::*;

impl crate::downloads::FileSaver for SessionMedia {
    fn save(
        &self,
        session: SessionId,
        id: String,
        dest: PathBuf,
        progress: Arc<crate::downloads::Progress>,
    ) -> crate::images::store::BoxFuture<'static, Result<u64, crate::downloads::SaveError>> {
        use crate::downloads::{MAX_DOWNLOAD_BYTES, SaveError, file_path, write_pieces};
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let path = file_path(&id)?;
            let (transport, token) = found.ok_or(SaveError::NoSession)?;
            let mut body = transport
                .download_media(&path, Some(&token), MAX_DOWNLOAD_BYTES)
                .await?;
            write_pieces(&mut body, &dest, &progress).await
        })
    }

    fn open_dir(&self, session: SessionId) -> Option<PathBuf> {
        let inner = self.inner.upgrade()?;
        let reg = lock(&inner.registry);
        let blobs = reg
            .sessions
            .get(&session)?
            .account
            .as_ref()?
            .blobs
            .clone()?;
        // The blob cache sits in the account's cache folder (D-153).
        Some(blobs.parent()?.join(owncord_persist::OPENED_DIR))
    }
}
