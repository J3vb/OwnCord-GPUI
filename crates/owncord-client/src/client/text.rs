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
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let (transport, token) = found.ok_or(TransportError::Closed)?;
            transport.get_media_head(&path, Some(&token), max).await
        })
    }
}
