//! The parts of videos in messages.

use std::ops::Range;

use owncord_transport::MediaPart;

use super::*;
use crate::videos::PartFetch;

impl ClientHandle {
    /// The fetch seam for videos in messages: parts of a file with the
    /// session's transport and token, as an automatic video load.
    pub fn video_fetch(&self) -> Arc<dyn PartFetch> {
        Arc::new(SessionMedia {
            inner: Arc::downgrade(&self.inner),
        })
    }
}

impl PartFetch for SessionMedia {
    fn fetch_part(
        &self,
        session: SessionId,
        id: String,
        range: Range<u64>,
        whole: u64,
    ) -> crate::images::store::BoxFuture<'static, Result<MediaPart, TransportError>> {
        let found = self.inner.upgrade().and_then(|inner| {
            let reg = lock(&inner.registry);
            let entry = reg.sessions.get(&session)?;
            Some((Arc::clone(entry.media.as_ref()?), entry.token.clone()))
        });
        Box::pin(async move {
            let path = crate::downloads::file_path(&id).map_err(|_| TransportError::Closed)?;
            let (transport, token) = found.ok_or(TransportError::Closed)?;
            let kind = Some(MediaKind::Video);
            (transport.get_media_part(&path, Some(&token), kind, range, whole)).await
        })
    }
}
