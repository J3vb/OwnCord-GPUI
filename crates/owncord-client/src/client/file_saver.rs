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
        let calls = self.calls_of(session);
        Box::pin(async move {
            let path = file_path(&id)?;
            let calls = calls.ok_or(SaveError::NoSession)?;
            let (transport, token) = (calls.transport(), Some(calls.token()));
            let mut body = (transport.download_media(&path, token, MAX_DOWNLOAD_BYTES)).await?;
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
