//! A part of a file, for a video that plays while it arrives.

use std::ops::Range;

use reqwest::StatusCode;
use reqwest::header::{CONTENT_RANGE, HeaderMap, HeaderValue, RANGE};
use secrecy::SecretString;

use super::{Failed, MediaKind};
use crate::error::TransportError;
use crate::kept::Reads;
use crate::transport::Transport;

/// Some bytes of a file.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaPart {
    /// Where in the file they start.
    pub start: u64,
    /// The size of the file.
    pub total: u64,
    /// The bytes.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for MediaPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaPart")
            .field("start", &self.start)
            .field("total", &self.total)
            .field("len", &self.bytes.len())
            .finish()
    }
}

impl Transport {
    /// `GET` the bytes in `range` of a server media route, as
    /// [`get_media`](Self::get_media) does a whole file: fewer at the end of
    /// the file. What stands between may leave out the range and send the
    /// file whole; that is taken when it is at most `whole` bytes.
    ///
    /// # Errors
    ///
    /// [`TransportError::BodyTooLarge`] for a body over those limits, else as
    /// [`get_media`](Self::get_media).
    pub async fn get_media_part(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        kind: Option<MediaKind>,
        range: Range<u64>,
        whole: u64,
    ) -> Result<MediaPart, TransportError> {
        let paths = self.media_paths(path, kind)?;
        if let Some(labelled) = &paths.labelled {
            match self.part_once(labelled, bearer, &range, whole).await {
                Err(failed) if failed.is_label_refused() => {}
                other => return other.map_err(|f| f.error),
            }
        }
        let part = self.part_once(&paths.canonical, bearer, &range, whole);
        let part = part.await.map_err(|f| f.error)?;
        // A web page has no parts.
        self.media_got_without_label(
            &paths,
            part.start == 0 && part.bytes.len() as u64 == part.total,
        );
        Ok(part)
    }

    async fn part_once(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        range: &Range<u64>,
        whole: u64,
    ) -> Result<MediaPart, Failed> {
        let (url, mut headers) = self.media_request(path, bearer)?;
        let last = range.end.saturating_sub(1);
        let asked = HeaderValue::try_from(format!("bytes={}-{last}", range.start))
            .map_err(|_| TransportError::Io(std::io::ErrorKind::InvalidInput))?;
        headers.insert(RANGE, asked);
        let take = |response: reqwest::Response| async move {
            let response = self.media_file(response)?;
            let place = if response.status() == StatusCode::PARTIAL_CONTENT {
                let place = placed(response.headers()).filter(|(start, _)| *start == range.start);
                Some(place.ok_or(TransportError::Io(std::io::ErrorKind::InvalidData))?)
            } else {
                None
            };
            let cap = place.map_or(whole, |_| range.end.saturating_sub(range.start));
            let bytes = self.media_body(response, cap)?.rest().await?;
            // One that has less than was asked for would be asked for again
            // and again.
            let wanted = place.map(|(start, total)| range.end.min(total).saturating_sub(start));
            if wanted.is_some_and(|wanted| wanted != bytes.len() as u64) {
                return Err(TransportError::Io(std::io::ErrorKind::UnexpectedEof).into());
            }
            let (start, total) = place.unwrap_or((0, bytes.len() as u64));
            Ok(MediaPart {
                start,
                total,
                bytes,
            })
        };
        self.kept.read(Reads::Media, &url, &headers, take).await
    }
}

/// The start and the whole size in `Content-Range: bytes 0-99/1234`.
fn placed(headers: &HeaderMap) -> Option<(u64, u64)> {
    let range = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    let (range, total) = range.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, _) = range.split_once('-')?;
    Some((start.trim().parse().ok()?, total.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_a_start_and_a_size() {
        let read = |value: &'static str| {
            placed(&HeaderMap::from_iter([(
                CONTENT_RANGE,
                HeaderValue::from_static(value),
            )]))
        };
        assert_eq!(read("bytes 0-99/1234"), Some((0, 1234)));
        assert_eq!(read("bytes 100-1233/1234"), Some((100, 1234)));
        for other in ["bytes */1234", "bytes 0-99/*", "items 0-9/10", "bytes 5/9"] {
            assert_eq!(read(other), None, "{other}");
        }
    }
}
