//! The start of attached text files, for their previews.

use super::*;
use crate::text_files::TextFetch;

impl ClientHandle {
    /// The seam the preview cache fetches through: the start of a file of a
    /// live session, with its transport and token. A session that ended or
    /// has no transport answers
    /// [`TransportError::Closed`](owncord_transport::TransportError).
    pub fn text_fetch(&self) -> Arc<dyn TextFetch> {
        Arc::new(SessionMedia {
            inner: Arc::downgrade(&self.inner),
        })
    }
}

impl TextFetch for SessionMedia {
    fn head(
        &self,
        session: SessionId,
        path: String,
        max: usize,
    ) -> crate::images::BoxFuture<'_, Result<Vec<u8>, TransportError>> {
        let calls = self.calls_of(session);
        Box::pin(async move {
            let calls = calls.ok_or(TransportError::Closed)?;
            let (transport, token) = (calls.transport(), Some(calls.token()));
            transport.get_media_head(&path, token, max).await
        })
    }
}
