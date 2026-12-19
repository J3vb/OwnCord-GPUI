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

use std::sync::atomic::Ordering;

use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, VARY};
use secrecy::{ExposeSecret, SecretString};

use crate::error::{Phase, TransportError};
use crate::rest::{Transport, read_capped};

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
}

impl std::fmt::Debug for MediaReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaReply")
            .field("len", &self.bytes.len())
            .field("content_type", &self.content_type)
            .finish()
    }
}

/// A failed request and whether its reply carried `Vary: *` (the server's
/// mark on replies to extension paths).
struct Failed {
    error: TransportError,
    vary_star: bool,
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
        let (canonical, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        // Checked on the resolved path too, so `..` or an encoded dot can
        // never carry the bearer to another route.
        let routed = MEDIA_ROUTES.iter().any(|r| canonical.starts_with(r))
            && !canonical.contains('%')
            && self.addr().resolve(canonical)?.path() == canonical;
        if !routed {
            return Err(TransportError::ForeignOrigin);
        }
        let with_query = |p: &str| match query {
            Some(q) => format!("{p}?{q}"),
            None => p.to_owned(),
        };
        let labelled = kind
            .filter(|_| !self.media_suffix_stopped().load(Ordering::Relaxed))
            .filter(|_| suffixable(canonical))
            .map(|k| format!("{canonical}.{}", k.extension()));
        let Some(labelled) = labelled else {
            return self
                .media_once(&with_query(canonical), bearer, cap)
                .await
                .map_err(|f| f.error);
        };
        match self.media_once(&with_query(&labelled), bearer, cap).await {
            Err(Failed {
                error: TransportError::Http { status: 404, .. },
                vary_star: false,
            }) => {}
            other => return other.map_err(|f| f.error),
        }
        let reply = self
            .media_once(&with_query(canonical), bearer, cap)
            .await
            .map_err(|f| f.error)?;
        let page = reply
            .content_type
            .as_deref()
            .is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"));
        if !page {
            self.media_suffix_stopped().store(true, Ordering::Relaxed);
        }
        Ok(reply)
    }

    async fn media_once(
        &self,
        path: &str,
        bearer: Option<&SecretString>,
        cap: u64,
    ) -> Result<MediaReply, Failed> {
        let fail = |error| Failed {
            error,
            vary_star: false,
        };
        let url = self.addr().resolve(path).map_err(fail)?;
        let mut request = self
            .http()
            .get(url)
            .header(ACCEPT, HeaderValue::from_static("*/*"));
        if let Some(token) = bearer {
            let mut value = HeaderValue::from_str(&format!("Bearer {}", token.expose_secret()))
                .map_err(|_| fail(TransportError::Io(std::io::ErrorKind::InvalidInput)))?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        let mut response = request
            .send()
            .await
            .map_err(|e| fail(TransportError::from_reqwest(&e, Phase::Request)))?;
        let vary_star = response
            .headers()
            .get(VARY)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() == "*");
        let status = response.status();
        if status.is_redirection() {
            return Err(fail(TransportError::Redirect));
        }
        if !status.is_success() {
            return Err(Failed {
                error: TransportError::Http {
                    status: status.as_u16(),
                    api_code: None,
                },
                vary_star,
            });
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = read_capped(&mut response, cap).await.map_err(fail)?;
        Ok(MediaReply {
            bytes,
            content_type,
        })
    }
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
