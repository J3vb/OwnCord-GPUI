//! Media fetches from the server's own routes (TLS-8): attachments, their
//! previews, custom emoji, stickers and link-card thumbnails.
//!
//! The bearer goes only to these routes. An automatic load asks for the path
//! with a label extension (`.webp`, `.mp4`, `.mp3`), which request filters in
//! front of a server let through; the server ignores it, and marks every
//! reply to such a path `Vary: *`. A 404 without that mark came from
//! something in front of the server: the canonical path is asked once, and
//! when it serves a file this transport stops adding extensions (api.md
//! "Media routes", the current client's `attachmentServerFetch.ts`).

mod part;

use std::sync::atomic::Ordering;

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_DISPOSITION, CONTENT_TYPE, HeaderMap, HeaderValue, RANGE, VARY,
};
use secrecy::SecretString;
use url::Url;

use crate::error::{Phase, TransportError};
use crate::kept::Reads;
use crate::transport::Transport;
use crate::transport::rest::{bearer_value, is_filter_page, is_web_page};

pub use part::MediaPart;

/// What an automatic media load fetches; it picks the label extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    /// A picture (`.webp`).
    Image,
    /// A video (`.mp4`).
    Video,
    /// A sound (`.mp3`).
    Audio,
}

impl MediaKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Image => "webp",
            Self::Video => "mp4",
            Self::Audio => "mp3",
        }
    }
}

/// A media reply.
#[derive(Clone, PartialEq, Eq)]
pub struct MediaReply {
    /// The body, at most the cap asked for.
    pub bytes: Vec<u8>,
    /// The `Content-Type` the server sent: a hint only (IMG-2).
    pub content_type: Option<String>,
    /// The server marked it as the still of an animation (a small preview
    /// of a profile picture that moves).
    pub animated: bool,
}

impl std::fmt::Debug for MediaReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaReply")
            .field("len", &self.bytes.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}

/// The header on the still preview of an animated picture.
const ANIMATED: &str = "x-image-animated";

/// The longest a media file may take in all; a stalled body fails much
/// sooner (the request timeout between pieces).
pub(crate) const DOWNLOAD_LIMIT: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

/// A download under way ([`Transport::download_media`]).
pub struct MediaDownload {
    response: reqwest::Response,
    stall: std::time::Duration,
    cap: u64,
    read: u64,
}

impl std::fmt::Debug for MediaDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaDownload")
            .field("read", &self.read)
            .field("cap", &self.cap)
            .finish_non_exhaustive()
    }
}

impl MediaDownload {
    /// The body's length when the server announced it.
    #[must_use]
    pub fn length(&self) -> Option<u64> {
        self.response.content_length()
    }

    /// The next piece of the body, or `None` at its end.
    ///
    /// # Errors
    ///
    /// [`TransportError::Timeout`] when no piece arrives within the request
    /// timeout, [`TransportError::BodyTooLarge`] past the cap, or any other
    /// [`TransportError`].
    pub async fn chunk(&mut self) -> Result<Option<Vec<u8>>, TransportError> {
        let piece = tokio::time::timeout(self.stall, self.response.chunk())
            .await
            .map_err(|_| TransportError::Timeout(Phase::Body))?
            .map_err(|e| TransportError::from_reqwest(&e, Phase::Body))?;
        let Some(piece) = piece else {
            return Ok(None);
        };
        self.read = self
            .read
            .saturating_add(u64::try_from(piece.len()).unwrap_or(u64::MAX));
        if self.read > self.cap {
            return Err(TransportError::BodyTooLarge { cap: self.cap });
        }
        Ok(Some(piece.to_vec()))
    }

    /// All of the body.
    async fn rest(&mut self) -> Result<Vec<u8>, TransportError> {
        let mut bytes = Vec::new();
        while let Some(piece) = self.chunk().await? {
            bytes.extend_from_slice(&piece);
        }
        Ok(bytes)
    }
}

/// A failed request and whether its reply carried `Vary: *` (the server's
/// mark on replies to extension paths).
struct Failed {
    error: TransportError,
    vary_star: bool,
}

impl Failed {
    /// Whether something in front of the server refused the extension.
    fn is_label_refused(&self) -> bool {
        matches!(self.error, TransportError::Http { status: 404, .. }) && !self.vary_star
    }
}

/// A media route with a label extension and without.
struct Paths {
    labelled: Option<String>,
    canonical: String,
}

impl From<TransportError> for Failed {
    fn from(error: TransportError) -> Self {
        Self {
            error,
            vary_star: false,
        }
    }
}

impl AsRef<TransportError> for Failed {
    fn as_ref(&self) -> &TransportError {
        &self.error
    }
}

/// The routes that take the bearer and serve media.
const MEDIA_ROUTES: [&str; 4] = [
    "/api/v1/files/",
    "/api/v1/emoji/",
    "/api/v1/stickers/",
    "/api/v1/link-previews/images/",
];

/// Whether `path` (no query) is one of the media routes that accept a label
/// extension: `files/{id}`, `files/{id}/thumb`, `emoji/{id}/image`,
/// `stickers/{id}/image`, `link-previews/images/{hash}`.
fn suffixable(path: &str) -> bool {
    let seg = |s: &str| !s.is_empty() && !s.contains(['/', '.']);
    if let Some(rest) = path.strip_prefix("/api/v1/files/") {
        let id = rest.strip_suffix("/thumb").unwrap_or(rest);
        return seg(id);
    }
    if let Some(rest) = path.strip_prefix("/api/v1/link-previews/images/") {
        return seg(rest);
    }
    ["/api/v1/emoji/", "/api/v1/stickers/"].iter().any(|route| {
        path.strip_prefix(route)
            .and_then(|r| r.strip_suffix("/image"))
            .is_some_and(seg)
    })
}

impl Transport {
    /// `GET` a server media route (`path`, which may carry a query): the body,
    /// at most `cap` bytes, and its `Content-Type`. `kind` marks an automatic
    /// load and adds the label extension; a download the user asked for
    /// passes `None`.
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`] for a path outside the media routes
    /// or the server; any other [`TransportError`].
    pub async fn get_media(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        kind: Option<MediaKind>,
        cap: u64,
    ) -> Result<MediaReply, TransportError> {
        let paths = self.media_paths(path, kind)?;
        if let Some(labelled) = &paths.labelled {
            match self.media_once(labelled, bearer, cap).await {
                Err(failed) if failed.is_label_refused() => {}
                other => return other.map_err(|f| f.error),
            }
        }
        let reply = self
            .media_once(&paths.canonical, bearer, cap)
            .await
            .map_err(|f| f.error)?;
        let page = reply
            .content_type
            .as_deref()
            .is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"));
        self.media_got_without_label(&paths, page);
        Ok(reply)
    }

    /// What to ask for `path`, checked. `kind` gives it a label.
    fn media_paths(&self, path: &str, kind: Option<MediaKind>) -> Result<Paths, TransportError> {
        let (canonical, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        self.check_media_route(canonical)?;
        let with_query = |p: &str| match query {
            Some(q) => format!("{p}?{q}"),
            None => p.to_owned(),
        };
        let labelled = kind
            .filter(|_| !self.media_suffix_stopped().load(Ordering::Relaxed))
            .filter(|_| suffixable(canonical))
            .map(|k| with_query(&format!("{canonical}.{}", k.extension())));
        Ok(Paths {
            labelled,
            canonical: with_query(canonical),
        })
    }

    /// The canonical path gave a file, or a web `page`. When it was asked
    /// because the label was refused, labels stop.
    fn media_got_without_label(&self, paths: &Paths, page: bool) {
        if paths.labelled.is_some() && !page {
            self.media_suffix_stopped().store(true, Ordering::Relaxed);
        }
    }

    /// Refuses a path outside the media routes. Checked on the resolved
    /// path too, so `..` or an encoded dot can never carry the bearer to
    /// another route.
    fn check_media_route(&self, canonical: &str) -> Result<(), TransportError> {
        let routed = MEDIA_ROUTES.iter().any(|r| canonical.starts_with(r))
            && !canonical.contains('%')
            && self.addr().resolve(canonical)?.path() == canonical;
        if routed {
            Ok(())
        } else {
            Err(TransportError::ForeignOrigin)
        }
    }

    fn media_request(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
    ) -> Result<(Url, HeaderMap), TransportError> {
        let url = self.addr().resolve(path)?;
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("*/*"));
        if let Some(token) = bearer {
            headers.insert(AUTHORIZATION, bearer_value(token)?);
        }
        Ok((url, headers))
    }

    /// Starts a download the user asked for: `GET` of a media route
    /// (`path`, no label extension) whose body is read in pieces with
    /// [`MediaDownload::chunk`], at most `cap` bytes in all. The whole
    /// download may take as long as it needs; a body that stalls for the
    /// request timeout fails.
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`] for a path outside the media
    /// routes, [`TransportError::BodyTooLarge`] when the announced length
    /// is over `cap`, or any other [`TransportError`].
    pub async fn download_media(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: u64,
    ) -> Result<MediaDownload, TransportError> {
        let response = self.open_media(path, bearer, None).await?;
        self.media_body(response, cap)
    }

    /// The first `max` bytes of a media route (`path`, no label extension):
    /// they are asked for with a `Range`, and the body is read no further, so
    /// a server that sends the whole file costs no more.
    ///
    /// # Errors
    ///
    /// [`TransportError::ForeignOrigin`] for a path outside the media routes,
    /// or any other [`TransportError`].
    pub async fn get_media_head(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        max: usize,
    ) -> Result<Vec<u8>, TransportError> {
        let range = format!("bytes=0-{}", max.saturating_sub(1));
        let response = self.open_media(path, bearer, Some(range)).await?;
        let mut body = self.media_body(response, u64::MAX)?;
        let mut bytes = Vec::new();
        while bytes.len() < max {
            let Some(piece) = body.chunk().await? else {
                break;
            };
            bytes.extend_from_slice(&piece);
        }
        bytes.truncate(max);
        Ok(bytes)
    }

    /// The reply to a `GET` of a media route that serves the file.
    async fn open_media(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        range: Option<String>,
    ) -> Result<reqwest::Response, TransportError> {
        let canonical = path.split_once('?').map_or(path, |(p, _)| p);
        self.check_media_route(canonical)?;
        let response = self.media_response(path, bearer, range).await?;
        let status = response.status();
        if status.is_redirection() {
            return Err(TransportError::Redirect);
        }
        if !status.is_success() {
            if is_filter_page(status.as_u16(), response.headers()) {
                return Err(self.media_page(status));
            }
            return Err(TransportError::Http {
                status: status.as_u16(),
                api_code: None,
            });
        }
        if is_foreign_page(response.headers()) {
            return Err(self.media_page(status));
        }
        Ok(response)
    }

    /// The reply to a `GET` of `path`. Its body may take as long as it needs
    /// while it moves ([`MediaDownload::chunk`]).
    async fn media_response(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        range: Option<String>,
    ) -> Result<reqwest::Response, TransportError> {
        let (url, headers) = self.media_request(path, bearer)?;
        let mut request = self.http().get(url).headers(headers);
        if let Some(range) = range {
            request = request.header(RANGE, range);
        }
        let request = request.timeout(DOWNLOAD_LIMIT);
        tokio::time::timeout(self.options().request_timeout, request.send())
            .await
            .map_err(|_| TransportError::Timeout(Phase::Request))?
            .map_err(|e| TransportError::from_reqwest(&e, Phase::Request))
    }

    fn media_body(
        &self,
        response: reqwest::Response,
        cap: u64,
    ) -> Result<MediaDownload, TransportError> {
        if response.content_length().is_some_and(|n| n > cap) {
            return Err(TransportError::BodyTooLarge { cap });
        }
        Ok(MediaDownload {
            response,
            stall: self.options().request_timeout,
            cap,
            read: 0,
        })
    }

    async fn media_once(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: u64,
    ) -> Result<MediaReply, Failed> {
        let (url, headers) = self.media_request(path, bearer)?;
        self.kept
            .read(Reads::Media, &url, &headers, |response| {
                self.media_reply(response, cap)
            })
            .await
    }

    async fn media_reply(
        &self,
        response: reqwest::Response,
        cap: u64,
    ) -> Result<MediaReply, Failed> {
        let response = self.media_file(response)?;
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let animated = response
            .headers()
            .get(ANIMATED)
            .is_some_and(|v| v.as_bytes() == b"1");
        let bytes = self.media_body(response, cap)?.rest().await?;
        Ok(MediaReply {
            bytes,
            content_type,
            animated,
        })
    }

    /// `response` when it is a file of the server.
    fn media_file(&self, response: reqwest::Response) -> Result<reqwest::Response, Failed> {
        let vary_star = response
            .headers()
            .get(VARY)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "*");
        let status = response.status();
        if status.is_redirection() {
            return Err(TransportError::Redirect.into());
        }
        if !status.is_success() {
            if is_filter_page(status.as_u16(), response.headers()) {
                return Err(self.media_page(status).into());
            }
            return Err(Failed {
                error: TransportError::Http {
                    status: status.as_u16(),
                    api_code: None,
                },
                vary_star,
            });
        }
        if is_foreign_page(response.headers()) {
            return Err(self.media_page(status).into());
        }
        Ok(response)
    }
}

/// Whether a web page came that is not a stored file: the server names the
/// file in `Content-Disposition`, also for a `.html` someone uploaded.
fn is_foreign_page(headers: &HeaderMap) -> bool {
    is_web_page(headers) && !headers.contains_key(CONTENT_DISPOSITION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_five_route_shapes_take_an_extension() {
        for p in [
            "/api/v1/files/0b7c",
            "/api/v1/files/0b7c/thumb",
            "/api/v1/emoji/5/image",
            "/api/v1/stickers/5/image",
            "/api/v1/link-previews/images/abc",
        ] {
            assert!(suffixable(p), "{p}");
        }
        for p in [
            "/api/v1/files/",
            "/api/v1/files/a.png",
            "/api/v1/files/a/b",
            "/api/v1/emoji/5",
            "/api/v1/stickers/5/image/x",
            "/api/v1/users/5/avatar",
        ] {
            assert!(!suffixable(p), "{p}");
        }
    }
}
